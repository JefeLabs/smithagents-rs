//! A program's own sign-in folder of this daemon: `<home>/claude-config` for
//! Claude Code, `<home>/codex-home` for Codex. The daemon makes it and keeps
//! it private; the program writes its login into it. Nothing here reads,
//! writes, copies or removes anything inside it, and no message names a path.

use std::io;
use std::path::{Path, PathBuf};

use smithagents_core::agent::AgentProgram;

/// The folder of `program` under `home`; agy has none (it keeps its login
/// for the whole user).
pub fn own_folder(home: &Path, program: AgentProgram) -> Option<PathBuf> {
    match program {
        AgentProgram::ClaudeCode => Some(home.join("claude-config")),
        AgentProgram::Codex => Some(home.join("codex-home")),
        AgentProgram::Agy => None,
    }
}

/// Makes `path` (and its parents) and sets its mode to 0700 where the system
/// has modes, each time it is called. Reads, writes, copies and removes
/// nothing inside it.
///
/// # Errors
/// An error when `path` exists and is not a folder, or is a link (a link is
/// never followed), or when the folder cannot be made or its mode set. The
/// error names no path.
pub fn make_own_folder(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the sign-in folder is a link",
            ));
        }
        Ok(found) if !found.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the sign-in folder is not a folder",
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => create_private(path)?,
        Err(e) => return Err(e),
    }
    private(path)
}

/// Makes the folder and its parents; on unix the folder itself is born 0700,
/// so there is no moment it has the umask's mode.
fn create_private(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[cfg(unix)]
fn private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use smithagents_core::agent::AgentProgram;

    use super::*;

    #[test]
    fn an_own_folder_is_made_private_and_nothing_inside_it_is_touched() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = own_folder(tmp.path(), AgentProgram::Codex).unwrap();
        assert!(
            path.ends_with("codex-home") && own_folder(tmp.path(), AgentProgram::Agy).is_none()
        );
        make_own_folder(&path).unwrap();
        std::fs::write(path.join("auth.json"), b"stand-in").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        make_own_folder(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(std::fs::read(path.join("auth.json")).unwrap(), b"stand-in");
        let file = tmp.path().join("claude-config");
        std::fs::write(&file, b"x").unwrap();
        assert!(make_own_folder(&file).is_err());
        let link = tmp.path().join("linked");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(make_own_folder(&link).is_err());
    }

    #[test]
    fn claude_codes_folder_is_claude_config_and_an_error_names_no_path() {
        let tmp = tempfile::tempdir().unwrap();
        let path = own_folder(tmp.path(), AgentProgram::ClaudeCode).unwrap();
        assert!(path.ends_with("claude-config"));
        std::fs::write(&path, b"x").unwrap();
        let e = make_own_folder(&path).unwrap_err();
        assert!(!e.to_string().contains(tmp.path().to_str().unwrap()));
    }
}
