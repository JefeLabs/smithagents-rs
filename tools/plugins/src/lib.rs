//! Packs SmithAgents plugins: builds each plugin crate and writes
//! `<out>/<id>/plugin.toml` beside the entry file and the icon files the
//! manifest names, the layout the daemon discovers.
//!
//! Builds run `$CARGO` (else `cargo`) with `--target-dir target/plugin-pack`,
//! apart from the workspace's own target directory, so a test that packs the
//! fixtures does not wait on the `cargo test` that started it.
//!
//! Packed files are never group- or world-writable: discovery refuses those.
//!
//! Every pack in one process shares that build directory, and `cargo build`
//! replaces the artifacts it puts there even when nothing needed building:
//! it removes each one and links it again. So a pack holds one lock from
//! before its first build until it has read what it packs into memory, and
//! another pack's build never runs while it reads. Writing the packed files
//! needs no lock.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use smithagents_plugin_protocol::{HostMode, Manifest, ManifestError, CONTRACT_VERSION};

pub struct PackOptions {
    /// Build with the release profile.
    pub release: bool,
    pub out_dir: PathBuf,
    /// Also pack the test fixtures.
    pub fixtures: bool,
}

/// What [`pack`] wrote: one directory per plugin id under `dir`.
#[derive(Debug, Clone)]
pub struct Packed {
    pub dir: PathBuf,
    pub ids: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot run cargo: {0}")]
    Spawn(io::Error),
    #[error("cargo build failed ({status}):\n{stderr}")]
    Build { status: String, stderr: String },
    #[error("plugin {id}: the packed manifest is invalid: {source}")]
    Manifest { id: String, source: ManifestError },
    #[error("plugin {id} has no code, so its manifest must be its own plugin.toml")]
    NoManifestOfItsOwn { id: String },
    #[error("plugin {id} has no code, so its manifest must not name an entry file")]
    EntryWithoutCode { id: String },
}

/// Held by a pack of this process from before its first `cargo build` until
/// it has read the files it packs into memory (see the module's
/// documentation).
static BUILD: Mutex<()> = Mutex::new(());

/// [`BUILD`], whatever a pack that panicked while holding it left behind:
/// it guards no data.
fn hold_the_build() -> MutexGuard<'static, ()> {
    BUILD.lock().unwrap_or_else(PoisonError::into_inner)
}

const WASM_TARGET: &str = "wasm32-wasip2";
/// Manifests, icons, and WebAssembly components.
const FILE_MODE: u32 = 0o644;

/// One plugin this tool knows how to pack.
struct Spec {
    id: &'static str,
    name: &'static str,
    /// The plugin's crate directory, from the workspace root: the icon files
    /// its manifest names are copied from here.
    dir: &'static str,
    /// The Cargo package that builds the entry file; empty for `command`.
    package: &'static str,
    /// The package's library name: the entry file is `<lib>.wasm` for
    /// `wasm`; empty for `command`.
    lib: &'static str,
    /// `Wasm` or `Command` (which builds nothing).
    host: HostMode,
    /// How the manifest is written.
    manifest: ManifestSource,
    fixture: bool,
}

/// Where a plugin's manifest comes from.
#[derive(Clone, Copy)]
enum ManifestSource {
    /// The generated header followed by these parts.
    Generated(&'static [&'static str]),
    /// The plugin's own `plugin.toml`, whose `entry` is replaced with the
    /// built artifact name when applicable.
    Source(&'static str),
}

/// The fixture plugin's declarations, with the resources every mode runs:
/// one per behaviour.
const FIXTURE_DECLS: &str = r#"hosts = ["fixture.invalid"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["fixture.invalid"]

[[settings]]
key = "url"
label = "URL to fetch"
kind = "text"

[[settings]]
key = "ms"
label = "Milliseconds to sleep"
kind = "text"

[[resources]]
kind = "items"
label = "Three pages of two items"
interval_secs = 60

[[resources]]
kind = "http"
label = "GET the url setting"
interval_secs = 60

[[resources]]
kind = "post"
label = "POST the url setting"
interval_secs = 60

[[resources]]
kind = "auth"
label = "Fails with an auth error"
interval_secs = 60

[[resources]]
kind = "rate"
label = "Fails rate limited"
interval_secs = 60

[[resources]]
kind = "panic"
label = "Panics"
interval_secs = 60

[[resources]]
kind = "sleep"
label = "Sleeps for the ms setting"
interval_secs = 60

[[resources]]
kind = "huge"
label = "Too many items"
interval_secs = 60

[[resources]]
kind = "dupe"
label = "Duplicate ids"
interval_secs = 60
"#;

/// Behaviours only a WebAssembly host can stop.
const FIXTURE_WASM_ONLY: &str = r#"
[[resources]]
kind = "forever"
label = "Never done"
interval_secs = 60

[[resources]]
kind = "spin"
label = "Never returns"
interval_secs = 60

[[resources]]
kind = "bloat"
label = "Grows its memory without end"
interval_secs = 60
"#;

const PLUGINS: &[Spec] = &[
    Spec {
        id: "fixture-wasm",
        name: "Fixture (WebAssembly)",
        dir: "plugins/fixture-wasm",
        package: "smithagents-plugin-fixture-wasm",
        lib: "smithagents_plugin_fixture_wasm",
        host: HostMode::Wasm,
        manifest: ManifestSource::Generated(&[FIXTURE_DECLS, FIXTURE_WASM_ONLY]),
        fixture: true,
    },
    Spec {
        id: "fixture-wasm-fs",
        name: "Fixture that reads files (WebAssembly)",
        dir: "plugins/fixture-wasm-fs",
        package: "smithagents-plugin-fixture-wasm-fs",
        lib: "smithagents_plugin_fixture_wasm_fs",
        host: HostMode::Wasm,
        manifest: ManifestSource::Generated(&[FIXTURE_DECLS, FIXTURE_WASM_ONLY]),
        fixture: true,
    },
    Spec {
        id: "github",
        name: "GitHub",
        dir: "plugins/github",
        package: "smithagents-plugin-github-wasm",
        lib: "smithagents_plugin_github_wasm",
        host: HostMode::Wasm,
        manifest: ManifestSource::Source(include_str!("../../../plugins/github/plugin.toml")),
        fixture: false,
    },
    // A plugin whose host is `command` has no code: nothing is built, and
    // its folder holds its manifest alone.
    Spec {
        id: "workbrokr",
        name: "workbrokr",
        dir: "plugins/workbrokr",
        package: "",
        lib: "",
        host: HostMode::Command,
        manifest: ManifestSource::Source(include_str!("../../../plugins/workbrokr/plugin.toml")),
        fixture: false,
    },
];

/// The workspace this tool was built in.
pub fn workspace_root() -> PathBuf {
    let tool = Path::new(env!("CARGO_MANIFEST_DIR"));
    tool.parent()
        .and_then(Path::parent)
        .expect("tools/plugins sits two levels below the workspace root")
        .to_path_buf()
}

/// Where builds go: apart from the workspace's own target directory.
fn build_dir(root: &Path) -> PathBuf {
    root.join("target").join("plugin-pack")
}

/// Builds the plugins and writes `<out>/<id>/plugin.toml`, the entry file
/// and the icon files the manifest names for each. Files are replaced
/// atomically, so packing while another process reads the same directory is
/// safe.
pub fn pack(opts: &PackOptions) -> Result<Packed, PackError> {
    let specs: Vec<&Spec> = PLUGINS
        .iter()
        .filter(|s| opts.fixtures || !s.fixture)
        .collect();
    pack_specs(opts, &specs)
}

/// [`pack`] for `specs`, whatever `opts.fixtures` says.
fn pack_specs(opts: &PackOptions, specs: &[&Spec]) -> Result<Packed, PackError> {
    let root = workspace_root();

    // Before anything is built: `create_dir_all` leaves the mode to the
    // umask, and a folder that was already there keeps its own, while
    // discovery refuses a plugins folder that others can write. A folder
    // whose mode cannot be put right is found now, not after the builds.
    fs::create_dir_all(&opts.out_dir).map_err(io_at(&opts.out_dir))?;
    keep_others_from_writing(&opts.out_dir).map_err(io_at(&opts.out_dir))?;

    let wasm: Vec<&str> = specs
        .iter()
        .filter(|s| s.host == HostMode::Wasm)
        .map(|s| s.package)
        .collect();

    // What each plugin packs, read while the build is held.
    struct Built<'a> {
        spec: &'a Spec,
        /// The entry file's name; none for a plugin with no code.
        entry: Option<String>,
        manifest: String,
        parsed: Manifest,
        bytes: Vec<u8>,
    }
    let built = {
        let _build = hold_the_build();
        if !wasm.is_empty() {
            let mut cmd = cargo_build(&root, opts.release);
            cmd.args(["--target", WASM_TARGET]);
            run(cmd, &wasm)?;
        }
        let mut built = Vec::with_capacity(specs.len());
        for spec in specs {
            let (entry, out_dir) = match spec.host {
                HostMode::Wasm => (
                    Some(format!("{}.wasm", spec.lib)),
                    build_dir(&root).join(WASM_TARGET),
                ),
                // No code: no entry file.
                HostMode::Command | HostMode::InProcess | _ => (None, build_dir(&root)),
            };
            let manifest = manifest_text(spec, entry.as_deref())?;
            let parsed =
                Manifest::parse_strict(&manifest).map_err(|source| PackError::Manifest {
                    id: spec.id.to_string(),
                    source,
                })?;
            if parsed.entry() != entry.as_deref() {
                return Err(match entry {
                    Some(entry) => PackError::Manifest {
                        id: spec.id.to_string(),
                        source: ManifestError::BadEntry(entry),
                    },
                    None => PackError::EntryWithoutCode {
                        id: spec.id.to_string(),
                    },
                });
            }
            let bytes = match &entry {
                Some(entry) => {
                    let artifact = out_dir.join(profile(opts.release)).join(entry);
                    fs::read(&artifact).map_err(io_at(&artifact))?
                }
                None => Vec::new(),
            };
            built.push(Built {
                spec,
                entry,
                manifest,
                parsed,
                bytes,
            });
        }
        built
    };

    let mut ids = Vec::new();
    for b in built {
        let dir = opts.out_dir.join(b.spec.id);
        fs::create_dir_all(&dir).map_err(io_at(&dir))?;
        // As for the plugins folder above: discovery refuses a plugin's
        // folder that others can write.
        keep_others_from_writing(&dir).map_err(io_at(&dir))?;
        if let Some(entry) = &b.entry {
            write_atomic(&dir.join(entry), &b.bytes, FILE_MODE)?;
        }
        copy_icons(&b.parsed, &root.join(b.spec.dir), &dir)?;
        write_atomic(&dir.join("plugin.toml"), b.manifest.as_bytes(), FILE_MODE)?;
        ids.push(b.spec.id.to_string());
    }
    Ok(Packed {
        dir: opts.out_dir.clone(),
        ids,
    })
}

/// The fixtures, packed once per process into `target/plugin-pack/fixtures`
/// of this workspace. For tests; panics if packing fails.
pub fn pack_fixtures_once() -> &'static Packed {
    static PACKED: OnceLock<Packed> = OnceLock::new();
    PACKED.get_or_init(|| {
        let opts = PackOptions {
            release: true,
            out_dir: build_dir(&workspace_root()).join("fixtures"),
            fixtures: true,
        };
        pack(&opts).unwrap_or_else(|e| panic!("cannot pack the plugin fixtures: {e}"))
    })
}

/// A folder of a test's own inside the plugins folder of the running
/// executable (`<its directory>/plugins/<name>.<pid>.<n>`), removed when
/// dropped. Neither folder is writable by the group or others, as discovery
/// requires. Panics if it cannot be made, so the test executable's folder
/// must be writable.
///
/// The shared `plugins` folder stays behind, empty, in the build output
/// (another test may be using it), and a test process that is killed leaves
/// its own folder there too.
#[derive(Debug)]
pub struct BuiltinScratch {
    dir: PathBuf,
}

impl BuiltinScratch {
    pub fn new(name: &str) -> BuiltinScratch {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let exe = std::env::current_exe()
            .and_then(fs::canonicalize)
            .expect("the running executable has a path");
        let plugins = exe
            .parent()
            .expect("an executable sits in a directory")
            .join("plugins");
        let n = MADE.fetch_add(1, Ordering::Relaxed);
        let dir = plugins.join(format!("{name}.{}.{n}", std::process::id()));
        fs::create_dir_all(&dir)
            .and_then(|()| keep_others_from_writing(&plugins))
            .and_then(|()| keep_others_from_writing(&dir))
            .unwrap_or_else(|e| panic!("cannot make {}: {e}", dir.display()));
        BuiltinScratch { dir }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for BuiltinScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The manifest a plugin packs: `entry` is the file built for it, or none
/// for a plugin with no code, whose source file is packed as it is.
fn manifest_text(spec: &Spec, entry: Option<&str>) -> Result<String, PackError> {
    let Some(entry) = entry else {
        return match spec.manifest {
            ManifestSource::Source(text) => Ok(text.to_string()),
            ManifestSource::Generated(_) => Err(PackError::NoManifestOfItsOwn {
                id: spec.id.to_string(),
            }),
        };
    };
    Ok(match spec.manifest {
        ManifestSource::Generated(body) => format!(
            "id = \"{id}\"\nname = \"{name}\"\nversion = \"{version}\"\ncontract = {CONTRACT_VERSION}\nhost = \"{host}\"\nentry = \"{entry}\"\n{body}",
            id = spec.id,
            name = spec.name,
            version = env!("CARGO_PKG_VERSION"),
            host = spec.host,
            body = body.concat(),
        ),
        ManifestSource::Source(text) => with_entry(text, entry),
    })
}

/// `text` with its top-level `entry = ...` key naming `entry`, preserving
/// comments and formatting via `toml_edit`.
fn with_entry(text: &str, entry: &str) -> String {
    if let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() {
        doc["entry"] = toml_edit::value(entry);
        return doc.to_string();
    }
    text.to_string()
}

fn profile(release: bool) -> &'static str {
    if release {
        "release"
    } else {
        "debug"
    }
}

/// `$CARGO build` (else `cargo build`) into this workspace's pack directory.
fn cargo_build(root: &Path, release: bool) -> Command {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root)
        .arg("build")
        .arg("--target-dir")
        .arg(build_dir(root));
    if release {
        cmd.arg("--release");
    }
    cmd
}

/// Runs a build of `packages`. Its output is kept and shown only if the
/// build fails.
fn run(mut cmd: Command, packages: &[&str]) -> Result<(), PackError> {
    for package in packages {
        cmd.args(["-p", package]);
    }
    let out = cmd.output().map_err(PackError::Spawn)?;
    if out.status.success() {
        Ok(())
    } else {
        Err(PackError::Build {
            status: out.status.to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

/// Copies every icon file `manifest` names from the plugin's crate directory
/// `from` into its packed folder `to`, at the same relative path, with
/// [`FILE_MODE`]. A folder made on the way is kept from others' writing, as
/// discovery requires. A named file that does not exist fails the pack.
fn copy_icons(manifest: &Manifest, from: &Path, to: &Path) -> Result<(), PackError> {
    for (_, file) in manifest.icon_files() {
        let source = from.join(file);
        let bytes = fs::read(&source).map_err(io_at(&source))?;
        let mut folder = to.to_path_buf();
        if let Some((folders, _)) = file.rsplit_once('/') {
            for part in folders.split('/') {
                folder.push(part);
                fs::create_dir_all(&folder).map_err(io_at(&folder))?;
                keep_others_from_writing(&folder).map_err(io_at(&folder))?;
            }
        }
        write_atomic(&to.join(file), &bytes, FILE_MODE)?;
    }
    Ok(())
}

/// Writes through a uniquely named file in the same directory, then renames
/// it over `path`: a reader sees the old file or the new one, never a part.
/// The file gets `mode` on Unix, whatever the umask.
fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<(), PackError> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let n = WRITES.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
    let written = fs::write(&tmp, bytes)
        .and_then(|()| set_mode(&tmp, mode))
        .map_err(io_at(&tmp))
        .and_then(|()| fs::rename(&tmp, path).map_err(io_at(path)));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Takes the group's and others' write permission from `folder`, if they
/// have it; the rest of its mode stays. A `folder` that is a link is left
/// alone: discovery refuses a linked folder whatever its mode, and the
/// folder it points to is not the packer's to change.
///
/// Fails when others can write the folder and its mode cannot be changed
/// (it belongs to someone else): the daemon would load nothing from it.
#[cfg(unix)]
fn keep_others_from_writing(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(folder)?;
    let mode = meta.permissions().mode();
    if meta.file_type().is_symlink() || mode & 0o022 == 0 {
        return Ok(());
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(mode & !0o022)).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "others can write this folder and its mode cannot be changed ({e}); \
                 the daemon would not load plugins from it"
            ),
        )
    })
}

#[cfg(not(unix))]
fn keep_others_from_writing(_folder: &Path) -> io::Result<()> {
    Ok(())
}

fn io_at(path: &Path) -> impl Fn(io::Error) -> PackError + '_ {
    move |source| PackError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod no_code_tests {
    use super::*;

    const NO_CODE: Spec = Spec {
        id: "nocode",
        name: "No code",
        dir: "tools/plugins/tests/fixtures/iconic",
        package: "",
        lib: "",
        host: HostMode::Command,
        manifest: ManifestSource::Generated(&[]),
        fixture: true,
    };

    fn opts(out: &Path) -> PackOptions {
        PackOptions {
            release: true,
            out_dir: out.to_path_buf(),
            fixtures: true,
        }
    }

    #[test]
    fn a_plugin_with_no_code_and_no_manifest_of_its_own_is_refused_with_a_sentence() {
        let out = tempfile::tempdir().unwrap();
        let err = pack_specs(&opts(out.path()), &[&NO_CODE]).unwrap_err();
        assert!(matches!(&err, PackError::NoManifestOfItsOwn { id } if id == "nocode"));
        assert_eq!(
            err.to_string(),
            "plugin nocode has no code, so its manifest must be its own plugin.toml"
        );
    }

    #[test]
    fn a_source_manifest_that_names_an_entry_for_a_plugin_with_no_code_says_so() {
        // Its host is `wasm`, not `command`: the manifest must parse (a
        // `command` host refuses `entry` in `Manifest::parse`), so that the
        // packer's own comparison finds the entry the spec does not have.
        const NAMES_AN_ENTRY: Spec = Spec {
            manifest: ManifestSource::Source(
                "id = \"nocode\"\nname = \"No code\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"wasm\"\nentry = \"nocode.wasm\"\n",
            ),
            ..NO_CODE
        };
        let out = tempfile::tempdir().unwrap();
        let err = pack_specs(&opts(out.path()), &[&NAMES_AN_ENTRY]).unwrap_err();
        assert!(matches!(&err, PackError::EntryWithoutCode { id } if id == "nocode"));
        assert_eq!(
            err.to_string(),
            "plugin nocode has no code, so its manifest must not name an entry file"
        );
    }
}

#[cfg(test)]
mod entry_tests {
    use super::with_entry;

    #[test]
    fn only_the_top_level_entry_line_is_replaced() {
        let text =
            "# comment kept\nid = \"x\"\nentry = \"old.dylib\"\nhosts = []\n[[settings]]\nentry = \"kept\"\n";
        assert_eq!(
            with_entry(text, "new.so"),
            "# comment kept\nid = \"x\"\nentry = \"new.so\"\nhosts = []\n[[settings]]\nentry = \"kept\"\n"
        );
    }

    #[test]
    fn missing_top_level_entry_is_inserted_before_tables_preserving_comments() {
        let text = "# header comment\nid = \"x\"\nhost = \"wasm\"\n\n# section comment\n[[resources]]\nkind = \"items\"\n";
        assert_eq!(
            with_entry(text, "plugin.wasm"),
            "# header comment\nid = \"x\"\nhost = \"wasm\"\nentry = \"plugin.wasm\"\n\n# section comment\n[[resources]]\nkind = \"items\"\n"
        );
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    const PLAIN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1v1z"/></svg>"#;

    /// A plugin's manifest whose own icon is `plugin`, with one tool whose
    /// icon is `tool`.
    fn manifest(plugin: &str, tool: &str) -> Manifest {
        Manifest::parse(&format!(
            r#"id = "iconic"
name = "Iconic"
version = "0.1.0"
contract = 1
host = "wasm"
entry = "iconic.wasm"
icon = {{ file = "{plugin}" }}

[[resources]]
kind = "items"
label = "Items"
interval_secs = 60

[[tools]]
id = "items"
label = "Items"
resource = "items"
icon = {{ file = "{tool}" }}
"#
        ))
        .unwrap()
    }

    #[test]
    fn icon_files_are_packed_beside_the_entry_with_its_mode() {
        let source = tempfile::tempdir().unwrap();
        let packed = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("icons/tools")).unwrap();
        fs::write(source.path().join("icons/plugin.svg"), PLAIN).unwrap();
        fs::write(source.path().join("icons/tools/items.svg"), b"<svg/>").unwrap();
        // A folder others can write, left by an earlier, laxer run.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let icons = packed.path().join("icons");
            fs::create_dir(&icons).unwrap();
            fs::set_permissions(&icons, fs::Permissions::from_mode(0o777)).unwrap();
        }

        let m = manifest("icons/plugin.svg", "icons/tools/items.svg");
        copy_icons(&m, source.path(), packed.path()).unwrap();

        assert_eq!(
            fs::read(packed.path().join("icons/plugin.svg")).unwrap(),
            PLAIN.as_bytes()
        );
        assert_eq!(
            fs::read(packed.path().join("icons/tools/items.svg")).unwrap(),
            b"<svg/>"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| {
                fs::metadata(packed.path().join(p))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777
            };
            assert_eq!(mode("icons/plugin.svg"), FILE_MODE);
            assert_eq!(mode("icons/tools/items.svg"), FILE_MODE);
            // As for the plugin's folder: nobody else may write the icons'.
            assert_eq!(mode("icons"), 0o755);
            assert_eq!(mode("icons/tools") & 0o022, 0);
        }
    }

    #[test]
    fn a_named_icon_file_that_does_not_exist_fails_the_pack() {
        let source = tempfile::tempdir().unwrap();
        let packed = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("icons")).unwrap();
        fs::write(source.path().join("icons/plugin.svg"), PLAIN).unwrap();

        let m = manifest("icons/plugin.svg", "icons/missing.svg");
        let err = copy_icons(&m, source.path(), packed.path()).unwrap_err();

        match err {
            PackError::Io { path, source: e } => {
                assert_eq!(path, source.path().join("icons/missing.svg"));
                assert_eq!(e.kind(), io::ErrorKind::NotFound);
            }
            other => panic!("{other}"),
        }
    }

    /// The WASM fixture's code under a manifest that names an icon file,
    /// which `tests/fixtures/iconic` holds.
    const ICONIC: Spec = Spec {
        id: "iconic",
        name: "Iconic",
        dir: "tools/plugins/tests/fixtures/iconic",
        package: "smithagents-plugin-fixture-wasm",
        lib: "smithagents_plugin_fixture_wasm",
        host: HostMode::Wasm,
        manifest: ManifestSource::Generated(&[
            "icon = { file = \"icons/plugin.svg\" }\n",
            FIXTURE_DECLS,
            FIXTURE_WASM_ONLY,
        ]),
        fixture: true,
    };

    #[test]
    fn pack_copies_the_icon_files_a_manifest_names() {
        let out = tempfile::tempdir().unwrap();
        let opts = PackOptions {
            release: true,
            out_dir: out.path().to_path_buf(),
            fixtures: true,
        };

        let packed = pack_specs(&opts, &[&ICONIC]).unwrap();

        assert_eq!(packed.ids, ["iconic"]);
        let dir = out.path().join("iconic");
        let manifest = Manifest::parse(&fs::read_to_string(dir.join("plugin.toml")).unwrap());
        assert_eq!(manifest.unwrap().icon_files(), [(None, "icons/plugin.svg")]);
        let source = workspace_root().join(ICONIC.dir).join("icons/plugin.svg");
        assert_eq!(
            fs::read(dir.join("icons/plugin.svg")).unwrap(),
            fs::read(source).unwrap()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| fs::metadata(dir.join(p)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode("icons/plugin.svg"), FILE_MODE);
            assert_eq!(mode("icons"), 0o755);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn written_files_get_the_mode_asked_for_whatever_the_umask() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        // Neither mode is what the usual umasks give a new file.
        for mode in [0o600, 0o755] {
            write_atomic(&path, b"x", mode).unwrap();
            let got = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(got, mode, "{got:o}");
        }
    }
}
