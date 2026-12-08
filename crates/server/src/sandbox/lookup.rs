//! Which file is a sandbox tool's (`box`, `sbx`): a flag's file, else the
//! folders below, and under the guard (`SMITHAGENTS_NO_SANDBOX_LOOKUP=1`) the
//! flag alone. Runs nothing.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo};

/// The environment variable that, when exactly `1`, keeps the daemon from
/// finding a sandbox tool anywhere but where a flag gives it. Exactly `1`
/// guards: unset, empty, `0` and anything else do not. The repository's
/// `.cargo/config.toml` sets it to `1` for every program cargo runs, as it
/// does [`crate::plugins::NO_PROGRAM_LOOKUP`]. Under it only a flag counts.
pub const NO_SANDBOX_LOOKUP: &str = "SMITHAGENTS_NO_SANDBOX_LOOKUP";

/// The folders a sandbox tool is looked for in: `path`'s,
/// `/opt/homebrew/bin`, `/usr/local/bin`, then `<home>/.local/bin` when
/// `home` is given. No mise shims folder.
pub fn sandbox_dirs(path: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    if let Some(home) = home {
        dirs.push(home.join(".local/bin"));
    }
    dirs
}

/// Which file is a tool's: runs nothing. `Debug` prints no path.
#[derive(Clone)]
pub struct SandboxLookup {
    finder: CommandFinder,
    command: String,
    guarded: bool,
}

impl SandboxLookup {
    /// A quiet `CommandFinder::new(dirs)` (it never warns of a folder, which
    /// would put the folder in the log), `flag` as `command`'s override and,
    /// when `guarded`, `command` never looked up in the folders.
    pub fn new(
        command: &str,
        dirs: Vec<PathBuf>,
        flag: Option<CommandOverride>,
        guarded: bool,
    ) -> SandboxLookup {
        let mut finder = CommandFinder::new(dirs).quiet();
        if let Some(flag) = flag {
            finder = finder.with_override(command, flag);
        }
        if guarded {
            finder = finder.never_looked_up(command);
        }
        SandboxLookup {
            finder,
            command: command.to_owned(),
            guarded,
        }
    }

    /// The tool's file. A flag's file that cannot be run is
    /// [`SandboxFile::FlagUnusable`] (the folders are never searched in its
    /// place); a flag that names a command is looked up under that name; with
    /// no flag and the guard on, [`SandboxFile::Guarded`], without a look at
    /// any folder. Under the guard a flag that names a command is the same as
    /// no flag: `Guarded`, since it would look the name up in the folders;
    /// only a file counts under the guard.
    pub fn file(&self) -> SandboxFile {
        let flag = self.finder.overridden(&self.command).map(|over| &over.to);
        match flag {
            Some(OverrideTo::Path(path)) => match self.finder.find(&self.command) {
                Some(found) => SandboxFile::Found {
                    path: found,
                    flagged: true,
                },
                None => SandboxFile::FlagUnusable(path.clone()),
            },
            // The finder's guard is skipped when an override names the
            // command, so a name is answered here.
            Some(OverrideTo::Name(_)) if self.guarded => SandboxFile::Guarded,
            Some(OverrideTo::Name(_)) => self.found(true),
            None if self.guarded => SandboxFile::Guarded,
            None => self.found(false),
        }
    }

    fn found(&self, flagged: bool) -> SandboxFile {
        match self.finder.find(&self.command) {
            Some(path) => SandboxFile::Found { path, flagged },
            None => SandboxFile::NotFound,
        }
    }
}

impl std::fmt::Debug for SandboxLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxLookup")
            .field("command", &self.command)
            .field("flagged", &self.finder.overridden(&self.command).is_some())
            .field("guarded", &self.guarded)
            .finish()
    }
}

/// What a lookup found. `Debug` prints no path.
#[derive(Clone, PartialEq, Eq)]
pub enum SandboxFile {
    /// The file to run; `flagged` when a flag gave it (or its name).
    Found {
        path: PathBuf,
        flagged: bool,
    },
    /// A flag's file, which is not a regular file with an execute bit.
    FlagUnusable(PathBuf),
    NotFound,
    /// The guard is on and no flag gave a file.
    Guarded,
}

impl std::fmt::Debug for SandboxFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SandboxFile::Found { flagged, .. } => f
                .debug_struct("Found")
                .field("path", &format_args!(".."))
                .field("flagged", flagged)
                .finish(),
            SandboxFile::FlagUnusable(_) => f.write_str("FlagUnusable(..)"),
            SandboxFile::NotFound => f.write_str("NotFound"),
            SandboxFile::Guarded => f.write_str("Guarded"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    use smithagents_plugin_host::{CommandOverride, OverrideTo};

    use super::*;

    /// A copy of `tests/common/sandbox.rs`' `canary`: a script `name` in `dir`
    /// whose run would write `ran` beside it.
    fn canary(dir: &Path, name: &str) -> PathBuf {
        smithagents_test_support::shell_script(&dir.join(name), "touch \"$(dirname \"$0\")/ran\"")
    }

    fn a_folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"))
    }

    fn flag(to: OverrideTo) -> Option<CommandOverride> {
        Some(CommandOverride {
            flag: "--box-bin".to_owned(),
            to,
        })
    }

    #[test]
    fn under_the_guard_the_lookup_finds_nothing_and_runs_nothing() {
        let dir = a_folder();
        let canary = canary(dir.path(), "box");
        let lookup = SandboxLookup::new("box", vec![dir.path().into()], None, true);
        assert_eq!(lookup.file(), SandboxFile::Guarded);
        assert!(!dir.path().join("ran").exists());
        let _ = canary;
    }

    #[test]
    fn unguarded_the_lookup_finds_the_file_and_runs_nothing() {
        let dir = a_folder();
        let file = canary(dir.path(), "box");
        let lookup = SandboxLookup::new("box", vec![dir.path().into()], None, false);
        assert_eq!(
            lookup.file(),
            SandboxFile::Found {
                path: file,
                flagged: false
            }
        );
        let none = SandboxLookup::new("sbx", vec![dir.path().into()], None, false);
        assert_eq!(none.file(), SandboxFile::NotFound);
        assert!(!dir.path().join("ran").exists());
    }

    #[test]
    fn a_flag_s_file_counts_under_the_guard() {
        let dir = a_folder();
        let file = canary(dir.path(), "box");
        let lookup = |to| SandboxLookup::new("box", vec![dir.path().into()], flag(to), true);
        assert_eq!(
            lookup(OverrideTo::Path(file.clone())).file(),
            SandboxFile::Found {
                path: file,
                flagged: true
            }
        );
        // A folder, and a file that cannot be run.
        let folder = dir.path().to_path_buf();
        assert_eq!(
            lookup(OverrideTo::Path(folder.clone())).file(),
            SandboxFile::FlagUnusable(folder)
        );
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "x").unwrap_or_else(|e| panic!("no file: {e}"));
        assert_eq!(
            lookup(OverrideTo::Path(plain.clone())).file(),
            SandboxFile::FlagUnusable(plain)
        );
        // A flag that names a command is looked up in the folders: the guard says no.
        assert_eq!(
            lookup(OverrideTo::Name("box".to_owned())).file(),
            SandboxFile::Guarded
        );
        // Unguarded, the name is looked up.
        let named = SandboxLookup::new(
            "sbx",
            vec![dir.path().into()],
            flag(OverrideTo::Name("box".to_owned())),
            false,
        );
        assert!(matches!(
            named.file(),
            SandboxFile::Found { flagged: true, .. }
        ));
        assert!(!dir.path().join("ran").exists());
    }

    #[test]
    fn a_lookup_s_debug_holds_no_path() {
        let dir = a_folder();
        let file = canary(dir.path(), "box");
        let lookup = SandboxLookup::new(
            "box",
            vec![dir.path().into()],
            flag(OverrideTo::Path(file)),
            false,
        );
        let shown = [format!("{lookup:?}"), format!("{:?}", lookup.file())];
        for text in &shown {
            assert!(!text.contains(&*dir.path().to_string_lossy()), "{text}");
        }
        let unusable = SandboxFile::FlagUnusable("/path/to/box".into());
        assert!(!format!("{unusable:?}").contains("/path/to"));
        assert!(!dir.path().join("ran").exists());
    }

    #[test]
    fn the_folders_are_path_homebrew_local_and_the_home_s_local_bin() {
        assert_eq!(
            sandbox_dirs(Some(OsStr::new("/a:/b")), Some(Path::new("/path/to/home"))),
            [
                PathBuf::from("/a"),
                "/b".into(),
                "/opt/homebrew/bin".into(),
                "/usr/local/bin".into(),
                "/path/to/home/.local/bin".into()
            ]
        );
        assert_eq!(
            sandbox_dirs(None, None),
            [PathBuf::from("/opt/homebrew/bin"), "/usr/local/bin".into()]
        );
        assert!(!sandbox_dirs(Some(OsStr::new("/usr/bin")), None)
            .iter()
            .any(|dir| dir.ends_with("shims")));
    }
}
