//! Private, atomic file writes for the app's own files under the home
//! directory (`app-settings.json`, `app-layout.json`, `app-state.json`,
//! `app-workspaces.json`).

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;

/// Creates `dir` and missing parents, setting mode `0o700` on Unix.
pub(crate) fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Creates a single directory `dir` (not recursive), setting mode `0o700` on Unix.
pub(crate) fn create_private_dir_single(dir: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Opens `path` as a fresh file (`create_new`), mode `0o600` on Unix.
#[cfg(unix)]
pub(crate) fn open_private_new(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Opens `path` as a read/write lock file (creating it if absent), mode `0o600` on Unix.
pub(crate) fn open_private_lock(path: &Path) -> io::Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Writes `bytes` to `dir/file_name` atomically: a fresh temp file in the
/// same directory (mode `0o600` on Unix), `fsync`, then atomic replace over
/// the target. A missing `dir` is created with mode `0o700` on Unix (an
/// existing one is left as it is). On failure the temp file is removed and
/// the old file, if any, is untouched.
pub(crate) fn write_private(dir: &Path, file_name: &str, bytes: &[u8]) -> io::Result<()> {
    if !dir.is_dir() {
        create_private_dir(dir)?;
    }
    #[cfg(unix)]
    {
        let (tmp, file) = create_temp(dir, file_name)?;
        let written = write_and_rename(file, bytes, &tmp, &dir.join(file_name));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }
    #[cfg(not(unix))]
    {
        let mut tmp = tempfile::Builder::new()
            .prefix(&format!(".{file_name}."))
            .suffix(".tmp")
            .tempfile_in(dir)?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        let dest = dir.join(file_name);
        tmp.persist(&dest).map_err(|e| e.error)?;
        Ok(())
    }
}

/// Creates a fresh, private (`0o600`) temp file with `create_new`, so a stale
/// file or symlink at the name is never reused or followed.
#[cfg(unix)]
fn create_temp(dir: &Path, file_name: &str) -> io::Result<(std::path::PathBuf, fs::File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    for _ in 0..16 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(
            ".{file_name}.{}.{nanos:x}.{n}.tmp",
            std::process::id()
        ));
        match open_private_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot find an unused temp file name",
    ))
}

#[cfg(unix)]
fn write_and_rename(mut file: fs::File, bytes: &[u8], tmp: &Path, dest: &Path) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, dest)
}
