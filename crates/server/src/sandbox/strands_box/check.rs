//! The check of Strands Box: `box --version`, bounded, run with box's own
//! environment.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use smithagents_core::sandbox::SandboxState;

use super::env::{BoxConfig, BoxEnv};
use super::runner::{call_box, BoxCall};
use crate::sandbox::service::SANDBOX_CHECK_FOR;
use crate::sandbox::ToolAnswer;

/// The most bytes of the version line that are read.
const VERSION_MAX: usize = 4096;

/// The version box's `--version` line says: the first `MAJOR.MINOR.PATCH` in
/// it.
#[must_use]
pub fn version_of_line(line: &str) -> Option<semver::Version> {
    let first = line.lines().next()?;
    first
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .find_map(|word| semver::Version::parse(word.trim_matches('.')).ok())
}

/// `box --version` under [`SANDBOX_CHECK_FOR`]: `ready` with the version
/// read, else `unknown`. Makes box's home and its `HOME` first (private to
/// the daemon's user), as every box call needs them.
pub async fn check_box(file: &Path, env: &BoxEnv, config: &BoxConfig) -> ToolAnswer {
    let unknown = ToolAnswer {
        state: SandboxState::Unknown,
        version: None,
        warnings: Vec::new(),
    };
    if private_folders(config).await.is_err() {
        return unknown;
    }
    let call = BoxCall {
        args: vec!["--version".to_owned()],
        cwd: config.box_home(),
        env: env.with([]),
        timeout: SANDBOX_CHECK_FOR,
        max_out: VERSION_MAX,
    };
    let Ok(answer) = call_box(file, call).await else {
        return unknown;
    };
    let version = (answer.code == Some(0))
        .then(|| version_of_line(&String::from_utf8_lossy(&answer.stdout)))
        .flatten();
    match version {
        Some(version) => ToolAnswer {
            state: SandboxState::Ready,
            version: Some(version.to_string()),
            warnings: Vec::new(),
        },
        None => unknown,
    }
}

/// Makes box's home and its `HOME`, each readable by the daemon's user only:
/// every folder is made with that mode as it is made, and one that was there
/// already is set to it.
pub(super) async fn private_folders(config: &BoxConfig) -> io::Result<()> {
    tokio::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(config.box_user_home())
        .await?;
    for folder in [config.box_home(), config.box_user_home()] {
        tokio::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use semver::Version;

    use super::*;

    #[test]
    fn the_version_is_the_first_of_the_first_line() {
        assert_eq!(version_of_line("box 0.3.3"), Some(Version::new(0, 3, 3)));
        assert_eq!(
            version_of_line("box version 0.10.2 (1a2b3c4)\nmore"),
            Some(Version::new(0, 10, 2))
        );
        assert_eq!(version_of_line("strands box, a build of the day"), None);
    }

    fn mode_of(folder: &Path) -> u32 {
        match std::fs::metadata(folder) {
            Ok(meta) => meta.permissions().mode() & 0o777,
            Err(e) => panic!("no folder {}: {e}", folder.display()),
        }
    }

    #[tokio::test]
    async fn every_folder_made_is_private_and_one_that_was_there_becomes_so() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let config = BoxConfig {
            home: tmp.path().join("daemon/home"),
            user_home: None,
            env: Vec::new(),
        };
        // The daemon's home is missing too: it is made private as it is made.
        private_folders(&config)
            .await
            .unwrap_or_else(|e| panic!("the folders were not made: {e}"));
        for folder in [
            config.home.clone(),
            config.box_home(),
            config.box_user_home(),
        ] {
            assert_eq!(mode_of(&folder), 0o700, "{}", folder.display());
        }
        // One that was there keeps no wider mode.
        std::fs::set_permissions(config.box_home(), std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("could not widen a folder: {e}"));
        private_folders(&config)
            .await
            .unwrap_or_else(|e| panic!("the folders were not made: {e}"));
        assert_eq!(mode_of(&config.box_home()), 0o700);
    }
}
