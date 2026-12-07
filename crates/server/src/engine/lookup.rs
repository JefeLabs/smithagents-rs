//! Which file is `docker`: `--docker-bin`, else the folders below, and under
//! the guard (`SMITHAGENTS_NO_ENGINE_LOOKUP=1`) the flag alone. Runs nothing.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo};

/// The engine's program.
pub const DOCKER: &str = "docker";
/// The daemon flag that gives the engine's file.
pub const DOCKER_BIN_FLAG: &str = "--docker-bin";

/// The folders `docker` is looked for in: `path`'s, `/opt/homebrew/bin`,
/// `/usr/local/bin`, then `<home>/.local/bin` and `<home>/.docker/bin` when
/// `home` is given. No mise shims folder.
pub fn engine_dirs(path: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    if let Some(home) = home {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".docker/bin"));
    }
    dirs
}

/// Which file is the engine's: runs nothing. `Debug` prints no path.
#[derive(Clone)]
pub struct EngineLookup {
    finder: CommandFinder,
    guarded: bool,
}

impl EngineLookup {
    /// A quiet `CommandFinder::new(dirs)` (it never warns of a folder, which
    /// would put the folder in the log), `flag` as `docker`'s override and,
    /// when `guarded`, `docker` never looked up in the folders.
    pub fn new(dirs: Vec<PathBuf>, flag: Option<CommandOverride>, guarded: bool) -> EngineLookup {
        let mut finder = CommandFinder::new(dirs).quiet();
        if let Some(flag) = flag {
            finder = finder.with_override(DOCKER, flag);
        }
        if guarded {
            finder = finder.never_looked_up(DOCKER);
        }
        EngineLookup { finder, guarded }
    }

    /// `--docker-bin <file>` alone, under the guard: what a test gives.
    pub fn flagged(file: &Path) -> EngineLookup {
        let flag = CommandOverride {
            flag: DOCKER_BIN_FLAG.to_owned(),
            to: OverrideTo::Path(file.to_path_buf()),
        };
        EngineLookup::new(Vec::new(), Some(flag), true)
    }

    /// The flag's override of `docker`, if one was given.
    pub fn flag(&self) -> Option<&CommandOverride> {
        self.finder.overridden(DOCKER)
    }

    /// Whether the guard is on.
    pub fn is_guarded(&self) -> bool {
        self.guarded
    }

    /// The engine's file. A flag's file that cannot be run is
    /// [`EngineFile::FlagUnusable`] (the folders are never searched in its
    /// place); a flag that names a command is looked up under that name; with
    /// no flag and the guard on, [`EngineFile::Guarded`], without a look at
    /// any folder. Under the guard a flag that names a command
    /// (`--docker-bin docker`, `--docker-bin podman`) is the same as no flag:
    /// `Guarded`, since it would look the name up in the folders; only a file
    /// counts under the guard.
    pub fn file(&self) -> EngineFile {
        match self.flag().map(|over| &over.to) {
            Some(OverrideTo::Path(path)) => match self.finder.find(DOCKER) {
                Some(found) => EngineFile::Found {
                    path: found,
                    flagged: true,
                },
                None => EngineFile::FlagUnusable(path.clone()),
            },
            // The finder's guard is skipped when an override names the
            // command, so a name (`docker`, `podman`) is answered here: under
            // the guard only a file counts.
            Some(OverrideTo::Name(_)) if self.guarded => EngineFile::Guarded,
            Some(OverrideTo::Name(_)) => self.found(true),
            None if self.guarded => EngineFile::Guarded,
            None => self.found(false),
        }
    }

    fn found(&self, flagged: bool) -> EngineFile {
        match self.finder.find(DOCKER) {
            Some(path) => EngineFile::Found { path, flagged },
            None => EngineFile::NotFound,
        }
    }
}

impl std::fmt::Debug for EngineLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineLookup")
            .field("flagged", &self.flag().is_some())
            .field("guarded", &self.guarded)
            .finish()
    }
}

/// What a lookup found. `Debug` prints no path.
#[derive(Clone, PartialEq, Eq)]
pub enum EngineFile {
    /// The file to run; `flagged` when `--docker-bin` gave it (or its name).
    Found {
        path: PathBuf,
        flagged: bool,
    },
    /// `--docker-bin`'s file, which is not a regular file with an execute bit.
    FlagUnusable(PathBuf),
    NotFound,
    /// The guard is on and no flag gave a file.
    Guarded,
}

impl std::fmt::Debug for EngineFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineFile::Found { flagged, .. } => f
                .debug_struct("Found")
                .field("path", &format_args!(".."))
                .field("flagged", flagged)
                .finish(),
            EngineFile::FlagUnusable(_) => f.write_str("FlagUnusable(..)"),
            EngineFile::NotFound => f.write_str("NotFound"),
            EngineFile::Guarded => f.write_str("Guarded"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_s_folders_are_path_then_the_usual_places() {
        assert_eq!(
            engine_dirs(
                Some(OsStr::new("/usr/bin:/bin")),
                Some(Path::new("/path/to/home"))
            ),
            [
                "/usr/bin",
                "/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/path/to/home/.local/bin",
                "/path/to/home/.docker/bin"
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            engine_dirs(None, None),
            ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from)
        );
        assert!(!engine_dirs(Some(OsStr::new("/usr/bin")), None)
            .iter()
            .any(|d| d.ends_with("shims")));
    }
}
