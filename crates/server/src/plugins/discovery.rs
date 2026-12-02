//! Plugin discovery: which directories hold a plugin that may load, and how
//! it is loaded. Native (dylib) plugins are kept to the built-in directory
//! twice: here, by their origin and by the checks below, and by the loader
//! crate, which opens no library outside the folder beside the executable.
//!
//! Trust model (Unix; other platforms have no permission bits to check and
//! skip these checks). The anchor is the directory holding the daemon
//! executable: whoever can write there can replace the daemon itself, so the
//! checks start at the built-in plugins directory and go down, never to its
//! ancestors. Everything that decides what code runs (the plugin directory,
//! `plugin.toml`, the entry file, and for built-in plugins also the built-in
//! root and the directories a symlinked entry passes through) must be owned
//! by the current user or root and not writable by group or others.
//!
//! Icon files are read as well, through the plugin directory only, and
//! checked to hold plain shapes. One that fails is left out with a note; it
//! never rejects the plugin.
//!
//! An installed plugin that declares `[provides.agent]` is refused, and so is
//! one whose host is `command`. A built-in plugin whose host is `command` has
//! no entry file: its manifest file is what is checked in the entry's place.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use smithagents_plugin_host::{
    check_svg, icon_version, DylibRuntime, IconError, LoadError, PluginRuntime, WasmEngine,
    WasmLimits, WasmRuntime, MAX_ICON_BYTES,
};
use smithagents_plugin_protocol::{HostMode, Manifest, ManifestError};

use super::agents::INSTALLED_AGENT_PROVIDER;
use super::clean_message;
use super::command_host::CommandHost;
use super::embedded::embedded_ids;

/// The longest a single call into a loaded plugin may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Larger manifests are refused.
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
/// Discovery's reason for an installed plugin one of whose actions is bound
/// to a command: the daemon runs only a built-in plugin's commands.
const INSTALLED_COMMAND_ACTION: &str =
    "an installed plugin's action cannot be fulfilled by a command";
/// Discovery's reason for an installed plugin whose host is `command`; logged
/// with its directory.
const INSTALLED_COMMAND_HOST: &str = "an installed plugin cannot be fulfilled by commands";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Shipped beside the daemon; may be native.
    Builtin,
    /// Placed by the user; never native.
    Installed,
}

/// Identifies a file on disk, so a replacement under the same name is noticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId(u64, u64);

fn file_id(meta: &fs::Metadata) -> FileId {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileId(meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        FileId(0, 0)
    }
}

/// An icon file of a plugin, read and checked when the plugin was
/// discovered.
#[derive(Debug, Clone)]
pub struct LoadedIcon {
    /// The tool whose icon it is, or `None` for the plugin's own.
    pub tool: Option<String>,
    /// The file's bytes, plain shapes only.
    pub bytes: Arc<[u8]>,
    /// Changes when the bytes do.
    pub version: String,
}

/// A plugin that passed discovery. Only [`discover`] makes one, so `origin`
/// cannot be forged.
#[derive(Debug, Clone)]
pub struct Discovered {
    manifest: Manifest,
    dir: PathBuf,
    origin: Origin,
    /// The entry file after resolving symlinks, as checked by `discover`.
    entry_path: PathBuf,
    entry_id: FileId,
    dir_id: FileId,
    icons: Vec<LoadedIcon>,
    notes: Vec<String>,
}

impl Discovered {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// The canonical path of the entry file that `discover` checked and
    /// `load_runtime` loads; for a command plugin, which has no entry file,
    /// it is the manifest.
    pub fn entry_path(&self) -> &Path {
        &self.entry_path
    }

    /// The icon files that loaded, in the order the manifest names them.
    pub fn icons(&self) -> &[LoadedIcon] {
        &self.icons
    }

    /// What loaded but is not honoured: each icon file that was refused, and
    /// why. Plain sentences that quote nothing from a file.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    pub fn into_manifest(self) -> Manifest {
        self.manifest
    }

    /// A copy claiming another origin, to test that `load_runtime` does not
    /// trust the field. Never use outside tests.
    #[cfg(feature = "test-util")]
    pub fn forged_origin_for_test(&self, origin: Origin) -> Discovered {
        Discovered {
            origin,
            ..self.clone()
        }
    }
}

/// A directory that holds no loadable plugin. `reason` is a plain sentence
/// for the user and carries no file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub dir: PathBuf,
    pub reason: String,
}

/// `<directory of the running executable>/plugins`, with the executable's
/// symlinks resolved so the directory is the real one: the folder the
/// loader opens native plugins from, and no other.
pub fn builtin_plugins_dir() -> Option<PathBuf> {
    smithagents_plugin_host::builtin_plugins_dir()
}

#[derive(Default)]
struct Scan {
    found: Vec<Discovered>,
    rejected: Vec<Rejected>,
    /// Every directory name under the root, loadable or not.
    names: Vec<String>,
}

/// Scans both directories. The id of a plugin compiled into the daemon is
/// refused in both. A built-in plugin, even a broken one, and every
/// directory name under an untrusted built-in root, keeps its id from an
/// installed plugin. A built-in root that is a symbolic link is not read, so
/// which ids it reserves is unknown: then no installed plugin loads either.
/// Results are sorted by id (rejections by directory).
pub fn discover(builtin: Option<&Path>, installed: &Path) -> (Vec<Discovered>, Vec<Rejected>) {
    let mut result = Scan::default();
    let mut reserved: Vec<String> = embedded_ids().map(str::to_string).collect();
    if let Some(dir) = builtin {
        let mut scan = Scan::default();
        scan_root(dir, Origin::Builtin, &reserved, &mut scan);
        reserved.append(&mut scan.names);
        result = scan;
    }
    let builtin_is_link =
        builtin.is_some_and(|b| fs::symlink_metadata(b).is_ok_and(|m| m.file_type().is_symlink()));
    if builtin_is_link {
        // Nothing to say when there is no installed directory either.
        if fs::symlink_metadata(installed).is_ok() {
            result.rejected.push(Rejected {
                dir: installed.to_path_buf(),
                reason: "the built-in plugins directory is a symbolic link; installed plugins are not loaded".into(),
            });
        }
    } else if overlaps(builtin, installed) {
        result.rejected.push(Rejected {
            dir: installed.to_path_buf(),
            reason: "the installed plugins directory overlaps the built-in one".into(),
        });
    } else {
        let mut scan = Scan::default();
        scan_root(installed, Origin::Installed, &reserved, &mut scan);
        result.found.append(&mut scan.found);
        result.rejected.append(&mut scan.rejected);
    }
    result
        .found
        .sort_by(|a, b| a.manifest.id.as_ref().cmp(b.manifest.id.as_ref()));
    result.rejected.sort_by(|a, b| a.dir.cmp(&b.dir));
    (result.found, result.rejected)
}

fn overlaps(builtin: Option<&Path>, installed: &Path) -> bool {
    let (Some(b), Ok(i)) = (
        builtin.and_then(|b| fs::canonicalize(b).ok()),
        fs::canonicalize(installed),
    ) else {
        return false;
    };
    b.starts_with(&i) || i.starts_with(&b)
}

fn scan_root(root: &Path, origin: Origin, reserved: &[String], out: &mut Scan) {
    let reject_root = |out: &mut Scan, reason: String| {
        out.rejected.push(Rejected {
            dir: root.to_path_buf(),
            reason,
        })
    };
    let root_meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => return reject_root(out, "the plugins directory cannot be read".into()),
    };
    if root_meta.file_type().is_symlink() {
        return reject_root(out, "the plugins directory is a symbolic link".into());
    }
    if !root_meta.is_dir() {
        return reject_root(out, "the plugins directory is not a directory".into());
    }
    if origin == Origin::Builtin {
        // Whoever can write here can add native code to the daemon. Nothing
        // is loaded, but the names still keep their ids from installed plugins.
        if let Err(reason) = trust(&root_meta, "the built-in plugins directory") {
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    if fs::symlink_metadata(entry.path())
                        .is_ok_and(|m| m.is_dir() || m.file_type().is_symlink())
                    {
                        if let Some(name) = entry.file_name().to_str() {
                            out.names.push(name.to_string());
                        }
                    }
                }
            }
            return reject_root(out, reason);
        }
    }
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return reject_root(out, "the plugins directory cannot be read".into()),
    };
    for entry in entries {
        let Ok(entry) = entry else {
            reject_root(out, "a directory entry cannot be read".into());
            continue;
        };
        let dir = entry.path();
        let meta = match fs::symlink_metadata(&dir) {
            Ok(meta) => meta,
            Err(_) => {
                out.rejected.push(Rejected {
                    dir,
                    reason: "the plugin directory cannot be inspected".into(),
                });
                continue;
            }
        };
        // Plain files beside the plugin directories are not plugins.
        if !meta.is_dir() && !meta.file_type().is_symlink() {
            continue;
        }
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            out.names.push(name.to_string());
        }
        match check_dir(&dir, &meta, origin, reserved) {
            Ok(found) => out.found.push(found),
            Err(reason) => out.rejected.push(Rejected { dir, reason }),
        }
    }
}

fn check_dir(
    dir: &Path,
    meta: &fs::Metadata,
    origin: Origin,
    reserved: &[String],
) -> Result<Discovered, String> {
    if meta.file_type().is_symlink() {
        return Err("the plugin directory is a symbolic link".into());
    }
    trust(meta, "the plugin directory")?;
    let manifest = read_manifest(&dir.join("plugin.toml"))?;

    let dir_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if dir_name != manifest.id.as_ref() {
        return Err(format!(
            "the directory name does not match the plugin id {}",
            manifest.id
        ));
    }
    // For a built-in directory, the ids compiled into the daemon; for an
    // installed one, those and every built-in directory's name.
    if reserved.iter().any(|n| n == manifest.id.as_ref()) {
        return Err("a built-in plugin has this id".into());
    }
    match manifest.host {
        HostMode::Dylib if origin == Origin::Installed => {
            return Err("native plugins can only be built in".into());
        }
        HostMode::Command if origin == Origin::Installed => {
            return Err(INSTALLED_COMMAND_HOST.into());
        }
        HostMode::Process | HostMode::InProcess => {
            return Err(format!("host mode {} is not supported yet", manifest.host));
        }
        _ => {}
    }
    if origin == Origin::Installed && manifest.provides.agent.is_some() {
        return Err(INSTALLED_AGENT_PROVIDER.into());
    }
    if origin == Origin::Installed && manifest.actions.iter().any(|a| a.command.is_some()) {
        return Err(INSTALLED_COMMAND_ACTION.into());
    }
    let (entry_path, entry_id) = entry_of(dir, &manifest, origin)?;
    let (icons, notes) = load_icons(dir, &manifest);
    Ok(Discovered {
        manifest,
        dir: dir.to_path_buf(),
        origin,
        entry_path,
        entry_id,
        dir_id: file_id(meta),
        icons,
        notes,
    })
}

/// Opens `path` without following a symlink and without blocking on a pipe.
fn open_plain(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        options.custom_flags(flags.bits() as i32);
    }
    options.open(path)
}

fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let unreadable = || "plugin.toml cannot be read".to_string();
    // Unix refuses a symlink in `open_plain`; elsewhere check beforehand.
    #[cfg(not(unix))]
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("plugin.toml is not a regular file".into());
    }
    // Check and read through one handle, so the file cannot change in between.
    let file = match open_plain(path) {
        Ok(file) => file,
        Err(_) if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) => {
            return Err("plugin.toml is not a regular file".into());
        }
        Err(_) => return Err(unreadable()),
    };
    let meta = file.metadata().map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err("plugin.toml is not a regular file".into());
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err("plugin.toml is larger than 256 KiB".into());
    }
    trust(&meta, "plugin.toml")?;
    let mut text = String::new();
    // The file may have grown since the check: read one byte past the limit.
    (&file)
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|_| unreadable())?;
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("plugin.toml is larger than 256 KiB".into());
    }
    Manifest::parse(&text).map_err(|e| match e {
        // Carries at most a line number.
        ManifestError::Toml { .. } => e.to_string(),
        ManifestError::UnsupportedContract(_) | ManifestError::EntryRequired(_) => {
            format!("plugin.toml is not valid: {e}")
        }
        // The rest would quote text from the file, so each has a fixed
        // sentence, kept beside the variants in the protocol crate.
        other => format!("plugin.toml is not valid: {}", other.rule()),
    })
}

/// What discovery checks, and `recheck` checks again, in the place of an
/// entry file: the entry file for a plugin with code, and for a plugin whose
/// host is `command` (it has no code) the manifest file itself, whose
/// canonical path and file id are then the entry's. One function for both, so
/// that discovery and the re-check cannot disagree.
fn entry_of(dir: &Path, manifest: &Manifest, origin: Origin) -> Result<(PathBuf, FileId), String> {
    if manifest.host != HostMode::Command {
        return check_entry(dir, manifest, origin);
    }
    let unreadable = || "plugin.toml cannot be read".to_string();
    let real = fs::canonicalize(dir.join("plugin.toml")).map_err(|_| unreadable())?;
    let meta = fs::metadata(&real).map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err("plugin.toml is not a regular file".into());
    }
    trust(&meta, "plugin.toml")?;
    Ok((real, file_id(&meta)))
}

/// Resolves the entry file and checks it. Returns its canonical path.
fn check_entry(
    dir: &Path,
    manifest: &Manifest,
    origin: Origin,
) -> Result<(PathBuf, FileId), String> {
    let name = manifest
        .entry
        .as_deref()
        .ok_or_else(|| "the manifest names no entry file".to_string())?;
    let entry = dir.join(name);
    let missing = || "the entry file does not exist".to_string();
    fs::symlink_metadata(&entry).map_err(|_| missing())?;
    // Compare resolved paths so a symlink cannot point out of the directory.
    let real_entry = fs::canonicalize(&entry).map_err(|_| missing())?;
    let real_dir =
        fs::canonicalize(dir).map_err(|_| "the plugin directory cannot be read".to_string())?;
    if !real_entry.starts_with(&real_dir) {
        return Err("the entry file is outside the plugin directory".into());
    }
    let meta = fs::metadata(&real_entry).map_err(|_| missing())?;
    if !meta.is_file() {
        return Err("the entry file is not a regular file".into());
    }
    trust(&meta, "the entry file")?;
    if origin == Origin::Builtin {
        // Native code: every directory the symlinks pass through counts too.
        let mut current = real_entry.parent();
        while let Some(parent) = current.filter(|p| *p != real_dir) {
            let meta = fs::metadata(parent)
                .map_err(|_| "the plugin directory cannot be read".to_string())?;
            trust(&meta, "a directory holding the entry file")?;
            current = parent.parent();
        }
    }
    Ok((real_entry, file_id(&meta)))
}

/// Reads and checks every icon file the manifest names. One that fails is
/// left out, and a note says why.
fn load_icons(dir: &Path, manifest: &Manifest) -> (Vec<LoadedIcon>, Vec<String>) {
    let mut icons = Vec::new();
    let mut notes = Vec::new();
    for (tool, path) in manifest.icon_files() {
        let checked = read_icon(dir, path)
            .and_then(|bytes| check_svg(&bytes).map(|()| bytes).map_err(|e| e.to_string()));
        match checked {
            Ok(bytes) => icons.push(LoadedIcon {
                tool: tool.map(str::to_string),
                version: icon_version(&bytes),
                bytes: bytes.into(),
            }),
            Err(reason) => notes.push(icon_note(tool, &reason)),
        }
    }
    (icons, notes)
}

/// The note for an icon file that is not loaded: whose icon it is and why.
pub(super) fn icon_note(tool: Option<&str>, reason: &str) -> String {
    let whose = tool.unwrap_or("the plugin");
    clean_message(&format!("icon for {whose}: {reason}"))
}

/// Reads the icon file at `path`, relative to the plugin directory `dir`,
/// if it is a regular file that passes [`trust`] and holds at most
/// [`MAX_ICON_BYTES`]. Reads no more than that and one byte.
fn read_icon(dir: &Path, path: &str) -> Result<Vec<u8>, String> {
    let file = open_inside(dir, path)?;
    let unreadable = || "the file cannot be read".to_string();
    let meta = file.metadata().map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err("the file is not a regular file".into());
    }
    trust(&meta, "the file")?;
    let too_large = || IconError::TooLarge.to_string();
    if meta.len() > MAX_ICON_BYTES as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    // The file may have grown since the check: read one byte past the limit.
    (&file)
        .take(MAX_ICON_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    if bytes.len() > MAX_ICON_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Why an icon's path is refused before anything is opened.
const NOT_PLAIN: &str = "its path is not a plain path inside the plugin directory";

/// Whether every part of `path` is a name: none empty (nor the path), `.`
/// or `..`, and none holding a backslash or a NUL byte. The manifest's rules
/// keep these out already; the walk does not count on it.
fn is_plain_path(path: &str) -> bool {
    path.split('/')
        .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', '\0']))
}

/// Opens `path`, a relative path of plain names, inside `dir`: each part is
/// opened from the directory before it without following a symbolic link,
/// so the file opened is inside `dir` whatever changes on disk meanwhile.
/// Each directory it is opened from must pass [`trust`], so nobody else can
/// change what it holds.
#[cfg(unix)]
fn open_inside(dir: &Path, path: &str) -> Result<fs::File, String> {
    use rustix::fs::{open, openat, Mode, OFlags};
    if !is_plain_path(path) {
        return Err(NOT_PLAIN.into());
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let unreadable = |holder: &str| format!("{holder} cannot be read");
    let mut holder = "the plugin directory";
    let mut at = fs::File::from(
        open(dir, flags | OFlags::DIRECTORY, Mode::empty()).map_err(|_| unreadable(holder))?,
    );
    let mut walked = dir.to_path_buf();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let meta = at.metadata().map_err(|_| unreadable(holder))?;
        trust(&meta, holder)?;
        holder = "a directory holding the icon";
        walked.push(part);
        let last = parts.peek().is_none();
        // Not blocking on a pipe in place of the file.
        let flags = flags
            | if last {
                OFlags::NONBLOCK
            } else {
                OFlags::DIRECTORY
            };
        at = fs::File::from(
            openat(&at, part, flags, Mode::empty()).map_err(|_| not_opened(&walked, last))?,
        );
    }
    Ok(at)
}

/// [`open_inside`] where a part cannot be opened from the one before it:
/// each part is looked at first, and a symbolic link is refused.
#[cfg(not(unix))]
fn open_inside(dir: &Path, path: &str) -> Result<fs::File, String> {
    if !is_plain_path(path) {
        return Err(NOT_PLAIN.into());
    }
    let mut walked = dir.to_path_buf();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        walked.push(part);
        let last = parts.peek().is_none();
        match fs::symlink_metadata(&walked) {
            Ok(meta) if !meta.file_type().is_symlink() && (last || meta.is_dir()) => {}
            _ => return Err(not_opened(&walked, last)),
        }
    }
    fs::File::open(&walked).map_err(|_| not_opened(&walked, true))
}

/// Why the part of an icon's path that ends at `walked` could not be
/// opened, from what is there now. `last` is whether it is the file itself.
fn not_opened(walked: &Path, last: bool) -> String {
    match fs::symlink_metadata(walked) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if last {
                "it is a symbolic link".into()
            } else {
                "a directory on its path is a symbolic link".into()
            }
        }
        Ok(meta) if !last && !meta.is_dir() => "the file does not exist".into(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "the file does not exist".into(),
        _ => "the file cannot be read".into(),
    }
}

/// Why a file may not be trusted with code, if it may not.
#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
enum Distrust {
    Owner,
    Writable,
}

/// Owned by `euid` or root, and not writable by group or others.
#[cfg(unix)]
fn distrust_for(uid: u32, mode: u32, euid: u32) -> Option<Distrust> {
    if uid != euid && uid != 0 {
        Some(Distrust::Owner)
    } else if mode & 0o022 != 0 {
        Some(Distrust::Writable)
    } else {
        None
    }
}

fn trust(meta: &fs::Metadata, what: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = rustix::process::geteuid().as_raw();
        match distrust_for(meta.uid(), meta.mode(), euid) {
            Some(Distrust::Owner) => {
                return Err(format!("{what} is not owned by the current user or root"));
            }
            Some(Distrust::Writable) => {
                return Err(format!("{what} is writable by other users"));
            }
            None => {}
        }
    }
    #[cfg(not(unix))]
    let _ = (meta, what);
    Ok(())
}

/// Builds the runtime for a discovered plugin. Refuses a native plugin that
/// is not built in, and re-checks the directory and entry file it is about
/// to load, since time has passed since `discover`. Without an `engine` only
/// native plugins can load.
/// A WebAssembly plugin is bound to the world its manifest's `contract`
/// names: from contract 2 on, it plans actions too.
pub async fn load_runtime(
    d: &Discovered,
    engine: Option<&WasmEngine>,
) -> Result<Arc<dyn PluginRuntime>, LoadError> {
    if d.manifest.host == HostMode::Dylib && d.origin != Origin::Builtin {
        return Err(LoadError::Refused {
            message: "native plugins can only be built in".into(),
        });
    }
    // The same reason as discovery's, whatever origin a copy claims.
    if d.manifest.host == HostMode::Command && d.origin != Origin::Builtin {
        return Err(LoadError::Refused {
            message: INSTALLED_COMMAND_HOST.into(),
        });
    }
    recheck(d).map_err(|message| LoadError::Refused { message })?;
    match d.manifest.host {
        // No code: the manager runs the plugin's commands itself.
        HostMode::Command => Ok(CommandHost::runtime()),
        HostMode::Dylib => Ok(Arc::new(DylibRuntime::load(&d.entry_path, CALL_TIMEOUT)?)),
        HostMode::Wasm => {
            let engine = engine.ok_or_else(|| LoadError::Refused {
                message: "the WebAssembly engine could not start".into(),
            })?;
            if d.manifest.contract >= smithagents_plugin_protocol::ACTIONS_CONTRACT {
                return Ok(Arc::new(
                    WasmRuntime::load_with_actions(engine, &d.entry_path, WasmLimits::default())
                        .await?,
                ));
            }
            Ok(Arc::new(
                WasmRuntime::load(engine, &d.entry_path, WasmLimits::default()).await?,
            ))
        }
        mode @ (HostMode::Process | HostMode::InProcess) => Err(LoadError::Refused {
            message: format!("host mode {mode} is not supported yet"),
        }),
    }
}

/// The plugin directory and entry file are still the ones `discover` checked.
fn recheck(d: &Discovered) -> Result<(), String> {
    let changed = || "the plugin changed on disk since it was discovered".to_string();
    let meta = fs::symlink_metadata(&d.dir).map_err(|_| changed())?;
    if meta.file_type().is_symlink() || !meta.is_dir() || file_id(&meta) != d.dir_id {
        return Err(changed());
    }
    trust(&meta, "the plugin directory")?;
    let (path, id) = entry_of(&d.dir, &d.manifest, d.origin)?;
    if path != d.entry_path || id != d.entry_id {
        return Err(changed());
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_user_or_root_may_own_code_and_nobody_else_may_write() {
        assert_eq!(distrust_for(501, 0o755, 501), None);
        assert_eq!(distrust_for(0, 0o644, 501), None);
        assert_eq!(distrust_for(502, 0o755, 501), Some(Distrust::Owner));
        assert_eq!(distrust_for(501, 0o775, 501), Some(Distrust::Writable));
        assert_eq!(distrust_for(501, 0o757, 501), Some(Distrust::Writable));
        assert_eq!(distrust_for(0, 0o777, 501), Some(Distrust::Writable));
        assert_eq!(distrust_for(502, 0o777, 501), Some(Distrust::Owner));
    }

    #[test]
    fn the_walk_to_an_icon_takes_plain_names_only() {
        use std::os::unix::fs::PermissionsExt;
        // The manifest keeps these out; the walk does not count on it.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("plugin");
        fs::create_dir_all(dir.join("icons")).unwrap();
        for (path, mode) in [
            (tmp.path().to_path_buf(), 0o755),
            (dir.clone(), 0o755),
            (dir.join("icons"), 0o755),
        ] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        }
        for file in [tmp.path().join("outside.svg"), dir.join("icons/inside.svg")] {
            fs::write(&file, b"<svg/>").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        }
        for path in [
            "../outside.svg",
            "icons/../../outside.svg",
            "./icons/inside.svg",
            "icons/./inside.svg",
            "icons//inside.svg",
            "/icons/inside.svg",
            "icons/",
            "",
            "icons\\inside.svg",
            "icons\\..\\..\\outside.svg",
            "icons/inside.svg\0",
            "icons\0/inside.svg",
        ] {
            assert_eq!(
                read_icon(&dir, path),
                Err("its path is not a plain path inside the plugin directory".into()),
                "{path}"
            );
        }
        assert_eq!(read_icon(&dir, "icons/inside.svg"), Ok(b"<svg/>".to_vec()));
    }
}
