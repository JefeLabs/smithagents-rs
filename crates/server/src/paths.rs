//! On-disk layout of the daemon's state root.

use std::io;
use std::path::{Path, PathBuf};

use smithagents_core::agent::Repo;

/// The state root (`~/.smithagents` unless `SMITHAGENTS_HOME` is set) and
/// everything placed under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub home: PathBuf,
}

impl Paths {
    /// `SMITHAGENTS_HOME` when set and non-empty, else `~/.smithagents`
    /// (relative `.smithagents` if no home directory can be found). The rule
    /// lives in `smithagents_core::daemon` so clients resolve the same home.
    pub fn from_env() -> Paths {
        Paths {
            home: smithagents_core::daemon::home_from_env(),
        }
    }

    #[cfg(test)]
    fn from_parts(override_home: Option<std::ffi::OsString>, user_home: Option<PathBuf>) -> Paths {
        Paths {
            home: smithagents_core::daemon::resolve_home(override_home, user_home),
        }
    }

    /// Holds the lockfile and instance lock; created with mode 0700 by the daemon.
    pub fn run_dir(&self) -> PathBuf {
        self.home.join("run")
    }

    pub fn db_path(&self) -> PathBuf {
        self.home.join("smithagents.db")
    }

    /// Sibling plugin cache database (`<home>/smithagents-cache.db`).
    pub fn plugin_cache_db_path(&self) -> PathBuf {
        crate::store::Store::cache_db_path(&self.db_path())
    }

    /// Agent worktrees live under here, one folder per repository (see
    /// [`Paths::repo_worktrees_dir`]).
    pub fn worktrees_dir(&self) -> PathBuf {
        self.home.join("worktrees")
    }

    /// Where `repo`'s agent worktrees are made:
    /// `worktrees_dir()/<repository folder name>-<first 8 hex digits of its id>`.
    /// The id keeps two repositories whose folders share a name apart.
    ///
    /// Worktrees made before the id was part of the name sit in
    /// `<repository folder name>/` and stay where they are: an agent's row
    /// holds its own path.
    pub fn repo_worktrees_dir(&self, repo: &Repo) -> PathBuf {
        let name = repo
            .path
            .file_name()
            .map_or_else(|| "repo".into(), |name| name.to_string_lossy());
        let id = repo.id.0.simple().to_string();
        self.worktrees_dir().join(format!("{name}-{}", &id[..8]))
    }

    /// A container agent's folders live under here, one folder per agent
    /// ([`Paths::agent_container_dir`]).
    pub fn containers_dir(&self) -> PathBuf {
        self.home.join("containers")
    }

    /// The folder a container agent's row names as its `worktree_path`:
    /// `containers_dir()/<agent id>`. It is empty and is the container
    /// engine command's working folder; the agent's work is in a volume.
    pub fn agent_container_dir(&self, id: smithagents_core::ids::AgentId) -> PathBuf {
        self.containers_dir().join(id.to_string())
    }

    /// The folders of the agents a sandbox tool keeps the work of, one folder
    /// per agent ([`Paths::sandbox_agent_dir`]).
    pub fn sandboxes_dir(&self) -> PathBuf {
        self.home.join("sandboxes")
    }

    /// The folder a sandboxed worktree agent's row names as its
    /// `worktree_path`: `sandboxes_dir()/<agent id>`. It is empty and is where
    /// the tool's client runs; the agent's work is in the tool's own copy.
    pub fn sandbox_agent_dir(&self, id: smithagents_core::ids::AgentId) -> PathBuf {
        self.sandboxes_dir().join(id.to_string())
    }

    /// Installed plugins live in `plugins_dir()/<id>/`.
    pub fn plugins_dir(&self) -> PathBuf {
        self.home.join("plugins")
    }

    /// Compiled WebAssembly components are cached here.
    pub fn wasm_cache_dir(&self) -> PathBuf {
        self.home.join("cache").join("wasm")
    }

    /// A feedback submission's uploads and temporary worktree live in a
    /// directory of their own under this one; nothing here outlives a run.
    pub fn feedback_tmp_dir(&self) -> PathBuf {
        self.home.join("tmp").join("feedback")
    }

    /// The folder each clone's empty template is made in; nothing here outlives a clone.
    pub fn clone_templates_dir(&self) -> PathBuf {
        self.home.join("clone-templates")
    }

    /// Where the daemon finds secrets: pointers, never values.
    pub fn secrets_path(&self) -> PathBuf {
        self.home.join("secrets.toml")
    }

    /// Creates the home with owner-only permissions (0700), tightening an
    /// existing one: it holds the chat transcripts and the token's lockfile.
    pub fn ensure_home(&self) -> io::Result<()> {
        ensure_private_dir(&self.home)
    }

    /// Creates the home (owner-only, see [`Paths::ensure_home`]), worktrees and
    /// database directories. The run directory is left to the daemon, which
    /// creates it with owner-only permissions.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        self.ensure_home()?;
        std::fs::create_dir_all(self.worktrees_dir())?;
        if let Some(parent) = self.db_path().parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(())
    }
}

/// Creates `dir` with mode 0700 (its missing parents with the default mode)
/// and sets 0700 on it if it already existed.
pub(crate) fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // The umask can only clear bits; this also tightens an existing directory.
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Replaces the file at `path` with `bytes` atomically: they go to a new
/// owner-only (0600) file beside it, `<name>.tmp`, which is synced and renamed
/// over `path`, so a reader sees the old file or the new one, never a partial
/// write. A write that fails leaves `path` as it was and removes the
/// temporary file. `path` itself is replaced: a link there is not followed.
///
/// Callers serialize their writes to one `path`: the temporary file's name is
/// fixed, so a second writer would remove the first one's temporary file,
/// and an edit could be lost or a partial file shown. This is the lockfile's
/// writer, and the lockfile has one writer, the daemon holding the instance
/// lock. A file of the owner's is written with [`replace_private_file`].
pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path
        .file_name()
        .ok_or_else(|| io::Error::other("the path names no file"))?
        .to_owned();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    // A temporary file left by a crash may have any mode; always start from a new one.
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let file = new_private_file(&tmp)?;
    rename_over(file, &tmp, path, bytes)
}

/// Replaces the file at `path` with `bytes` atomically, as
/// [`write_private_file`] does, through a temporary file beside it whose
/// name the owner's own files cannot have: `.<name>.<pid>-<n>.smithagents-tmp`,
/// `n` counting this process's writes. It is created new: a file of that
/// name already there is never opened, replaced or removed, and the next
/// name is tried. A write that fails removes its own temporary file and
/// leaves `path` as it was. `path` itself is replaced: a link there is not
/// followed.
pub(crate) fn replace_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    /// The next temporary file's number in this process.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    /// How many names are tried before the write gives up.
    const TRIES: usize = 16;

    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("the path names no file"))?
        .to_string_lossy()
        .into_owned();
    let mut last = io::Error::other("no temporary file could be made");
    for _ in 0..TRIES {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(
            ".{name}.{}-{n}.smithagents-tmp",
            std::process::id()
        ));
        match new_private_file(&tmp) {
            Ok(file) => return rename_over(file, &tmp, path, bytes),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Creates `path`, which must not exist, owner-only (0600) whatever the
/// umask, for writing.
fn new_private_file(path: &Path) -> io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

/// Writes `bytes` to `file`, the new file at `tmp`, and renames it over
/// `path`; removes `tmp` when either fails.
fn rename_over(file: std::fs::File, tmp: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let written = fill(file, bytes).and_then(|()| std::fs::rename(tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    written
}

/// Writes `bytes` to a new file, owner-only whatever the umask, and syncs it.
fn fill(mut file: std::fs::File, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    // The umask can only clear bits, but make the mode independent of it.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Creates `dir` (a real directory owned by the current user) with mode 0700,
/// or tightens an existing one to it. A symlink, a non-directory or a
/// directory owned by someone else is refused before any permission changes,
/// since `chmod` follows symlinks.
pub fn ensure_private_real_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use rustix::fs::{fchmod, fstat, open, Mode, OFlags};

        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let fd = open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io::Error::other(format!("not a real directory: {e}")))?;
        let meta = fstat(&fd).map_err(io::Error::from)?;
        if meta.st_uid != rustix::process::geteuid().as_raw() {
            return Err(io::Error::other("owned by another user"));
        }
        fchmod(&fd, Mode::from_raw_mode(0o700)).map_err(io::Error::from)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_home_resolution() {
        let user = Some(PathBuf::from("/users/me"));
        let default = Paths::from_parts(None, user.clone());
        assert_eq!(default.home, PathBuf::from("/users/me/.smithagents"));
        assert_eq!(
            Paths::from_parts(Some("".into()), user.clone()).home,
            default.home
        );
        let custom = Paths::from_parts(Some("/state".into()), user);
        assert_eq!(custom.home, PathBuf::from("/state"));
        assert_eq!(custom.run_dir(), PathBuf::from("/state/run"));
        assert_eq!(custom.db_path(), PathBuf::from("/state/smithagents.db"));
        assert_eq!(
            custom.plugin_cache_db_path(),
            PathBuf::from("/state/smithagents-cache.db")
        );
        assert_eq!(custom.worktrees_dir(), PathBuf::from("/state/worktrees"));
        assert_eq!(
            custom.feedback_tmp_dir(),
            PathBuf::from("/state/tmp/feedback")
        );
        assert_eq!(custom.secrets_path(), PathBuf::from("/state/secrets.toml"));
    }

    #[test]
    fn a_container_agent_s_folder_is_under_containers() {
        use smithagents_core::ids::AgentId;
        let paths = Paths {
            home: PathBuf::from("/state"),
        };
        let id = AgentId::new();
        assert_eq!(paths.containers_dir(), PathBuf::from("/state/containers"));
        assert_eq!(
            paths.agent_container_dir(id),
            PathBuf::from(format!("/state/containers/{id}"))
        );
    }

    #[test]
    fn sandbox_dirs_are_under_the_home() {
        use smithagents_core::ids::AgentId;
        let paths = Paths {
            home: PathBuf::from("/path/to/home"),
        };
        let id = AgentId::new();
        assert_eq!(
            paths.sandboxes_dir(),
            PathBuf::from("/path/to/home/sandboxes")
        );
        assert_eq!(
            paths.sandbox_agent_dir(id),
            PathBuf::from(format!("/path/to/home/sandboxes/{id}"))
        );
    }

    #[test]
    fn a_repositorys_worktree_folder_carries_its_id() {
        use smithagents_core::agent::SourceControl;
        use smithagents_core::ids::RepoId;

        let paths = Paths {
            home: PathBuf::from("/state"),
        };
        let repo = |path: &str| Repo {
            id: RepoId::new(),
            path: PathBuf::from(path),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: chrono::Utc::now(),
        };
        let (work, oss) = (repo("/work/app"), repo("/oss/app"));
        let hex = work.id.0.simple().to_string();
        assert_eq!(
            paths.repo_worktrees_dir(&work),
            PathBuf::from(format!("/state/worktrees/app-{}", &hex[..8]))
        );
        // The same folder name, another repository: another folder.
        assert_ne!(
            paths.repo_worktrees_dir(&work),
            paths.repo_worktrees_dir(&oss)
        );
        // A path with no last part still gets a folder of its own.
        let root = repo("/");
        let hex = root.id.0.simple().to_string();
        assert_eq!(
            paths.repo_worktrees_dir(&root),
            PathBuf::from(format!("/state/worktrees/repo-{}", &hex[..8]))
        );
    }

    #[test]
    fn ensure_dirs_creates_home_worktrees_and_db_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().join("a").join("home"),
        };
        paths.ensure_dirs().unwrap();
        paths.ensure_dirs().unwrap(); // idempotent
        assert!(paths.home.is_dir());
        assert!(paths.worktrees_dir().is_dir());
        assert!(paths.db_path().parent().unwrap().is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn ensure_dirs_makes_home_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().join("new-home"),
        };
        paths.ensure_dirs().unwrap();
        assert_eq!(mode(&paths.home), 0o700);

        // An existing home that others can read is tightened.
        let paths = Paths {
            home: tmp.path().join("old-home"),
        };
        std::fs::create_dir(&paths.home).unwrap();
        std::fs::set_permissions(&paths.home, std::fs::Permissions::from_mode(0o755)).unwrap();
        paths.ensure_dirs().unwrap();
        assert_eq!(mode(&paths.home), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_private_dir_is_refused_and_its_target_left_alone() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = tmp.path().join("link");
        symlink(&target, &link).unwrap();
        assert!(ensure_private_real_dir(&link).is_err());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);

        let file = tmp.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(ensure_private_real_dir(&file).is_err());

        let loose = tmp.path().join("a").join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o777)).unwrap();
        ensure_private_real_dir(&loose).unwrap();
        assert_eq!(
            std::fs::metadata(&loose).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let fresh = tmp.path().join("b").join("c");
        ensure_private_real_dir(&fresh).unwrap();
        assert_eq!(
            std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}
