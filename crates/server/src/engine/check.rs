//! What a check of the container engine finds: the engine's version, then,
//! when it is ready, whether the image is there. The engine is run with its
//! own list of variables only, for at most a given time, in a process group
//! of its own that is killed when the time is up.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use smithagents_core::intent::is_valid_image_name;
use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageState, ImageStatus};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};

use super::lookup::{EngineFile, EngineLookup};
use crate::child_env::{set_engine_env_from, GroupKiller};

/// The oldest engine SmithAgents runs: (major, minor).
pub const ENGINE_FLOOR: (u32, u32) = (20, 10);
/// The longest one run of the engine gets.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// The most of the engine's standard output a check reads.
pub const OUTPUT_MAX: u64 = 4096;
/// The image SmithAgents builds (`<n>` is 1 until a later Dockerfile raises it).
pub const BUILT_IMAGE: &str = "smithagents-agent:1";

pub const NOT_INSTALLED: &str = "Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.";
pub const NOT_RUNNING: &str = "Docker is installed but not running. Start it, then press Check.";
pub const GUARDED: &str = "Containers do not run here: this daemon was started with SMITHAGENTS_NO_ENGINE_LOOKUP=1 and no --docker-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_ENGINE_LOOKUP=0 to use containers.";

/// The sentence for a `--docker-bin` file that cannot be run. It names the
/// file, so it goes in the answer and never in a log.
pub fn file_unusable(file: &Path) -> String {
    format!(
        "The Docker program --docker-bin gives ({}) is not a file that can be run. Start the daemon with another --docker-bin.",
        file.display()
    )
}

/// The sentence for an engine older than [`ENGINE_FLOOR`].
pub fn too_old(version: EngineVersion) -> String {
    format!("Docker {version} is older than SmithAgents needs (20.10 or later).")
}

/// The sentence for an image that is not on the runtime.
pub fn image_missing(name: &str) -> String {
    format!("The image {name} is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.")
}

/// An engine's version as read from what it printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct EngineVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for EngineVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl EngineVersion {
    /// Whether (major, minor) reaches [`ENGINE_FLOOR`].
    pub fn is_new_enough(self) -> bool {
        (self.major, self.minor) >= ENGINE_FLOOR
    }
}

/// Docker's version text: the first line, trimmed; its leading run of digits
/// and dots; at least a major and a minor number, a missing patch read as 0,
/// each a `u32` (leading zeros are numbers: `19.03.12` is 19.3.12). What
/// follows (`+dfsg1`, `-rc.1`, a fourth number) is ignored. Anything else,
/// and text that is not UTF-8, reads as no version.
pub fn read_version(printed: &[u8]) -> Option<EngineVersion> {
    let first = printed.split(|byte| *byte == b'\n').next()?;
    let line = std::str::from_utf8(first).ok()?.trim();
    let run_end = line
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(line.len());
    let numbers = line[..run_end]
        .split('.')
        .take(3)
        .map(|part| part.parse::<u32>().ok())
        .collect::<Option<Vec<u32>>>()?;
    match numbers[..] {
        [major, minor] => Some(EngineVersion {
            major,
            minor,
            patch: 0,
        }),
        [major, minor, patch] => Some(EngineVersion {
            major,
            minor,
            patch,
        }),
        _ => None,
    }
}

/// What a check found, and the file it ran. `Debug` prints no path:
/// `status` through `ContainerEngineStatus`' own `Debug`, `file` as
/// `Some(..)` or `None`.
#[derive(Clone, PartialEq, Eq)]
pub struct EngineAnswer {
    pub status: ContainerEngineStatus,
    pub file: Option<PathBuf>,
}

impl std::fmt::Debug for EngineAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let file = if self.file.is_some() {
            "Some(..)"
        } else {
            "None"
        };
        f.debug_struct("EngineAnswer")
            .field("status", &self.status)
            .field("file", &format_args!("{file}"))
            .finish()
    }
}

impl EngineAnswer {
    /// Whether the answer was made for `image`: one that names no image (an
    /// engine-level answer) is for any.
    pub fn is_for(&self, image: &str) -> bool {
        self.status
            .image
            .as_ref()
            .is_none_or(|checked| checked.name == image)
    }

    /// Whether the engine is ready and its image present.
    pub fn is_usable(&self) -> bool {
        self.status.state == EngineState::Ready
            && self
                .status
                .image
                .as_ref()
                .is_some_and(|image| image.state == ImageState::Present)
    }

    /// An answer that ran nothing: a state and its sentence, no file.
    fn without_run(state: EngineState, sentence: String) -> EngineAnswer {
        EngineAnswer {
            status: ContainerEngineStatus {
                state,
                sentence: Some(sentence),
                ..ContainerEngineStatus::default()
            },
            file: None,
        }
    }

    /// An answer of a file that was run.
    fn of_run(file: PathBuf, status: ContainerEngineStatus) -> EngineAnswer {
        let path = Some(file.display().to_string());
        EngineAnswer {
            status: ContainerEngineStatus { path, ..status },
            file: Some(file),
        }
    }
}

/// Checks the engine, in this order: a flag's file that is not a file that
/// can be run is `file_unusable`; no flag and the guard on is `guarded`; no
/// file found is `not_installed`; else `docker version` is run: a file that
/// cannot be started is `file_unusable` (a flag's) or `not_installed` (a
/// lookup's), no answer in `timeout`, an exit status that is not 0 or an
/// answer that is not a version is `not_running`, a version under the floor
/// is `too_old`; else `ready`, and only then is `image` inspected when it is a
/// valid image name; otherwise the image is `missing` without a run. `snapshot`
/// is the daemon's environment as read once, filtered by the engine's list.
pub async fn check_engine(
    lookup: &EngineLookup,
    image: &str,
    timeout: Duration,
    snapshot: Vec<(OsString, OsString)>,
) -> EngineAnswer {
    match lookup.file() {
        EngineFile::Guarded => EngineAnswer::without_run(EngineState::Guarded, GUARDED.to_owned()),
        EngineFile::NotFound => {
            EngineAnswer::without_run(EngineState::NotInstalled, NOT_INSTALLED.to_owned())
        }
        EngineFile::FlagUnusable(file) => unusable(&file),
        EngineFile::Found { path, flagged } => {
            check_file(path, flagged, image, timeout, &snapshot).await
        }
    }
}

fn unusable(file: &Path) -> EngineAnswer {
    EngineAnswer::without_run(EngineState::FileUnusable, file_unusable(file))
}

/// Runs the engine found at `path`: its version, then its image.
async fn check_file(
    path: PathBuf,
    flagged: bool,
    image: &str,
    timeout: Duration,
    snapshot: &[(OsString, OsString)],
) -> EngineAnswer {
    let version_args = ["version", "--format", "{{.Server.Version}}"];
    let ran = match run_engine(&path, &version_args, timeout, snapshot).await {
        Ok(ran) => ran,
        // Its error is not kept: it can name the file.
        Err(RunFailed::Start) if flagged => return unusable(&path),
        Err(RunFailed::Start) => {
            return EngineAnswer::without_run(EngineState::NotInstalled, NOT_INSTALLED.to_owned())
        }
        Err(RunFailed::TimedOut) => return not_running(path),
    };
    let Some(version) = ran.success.then(|| read_version(&ran.stdout)).flatten() else {
        return not_running(path);
    };
    if !version.is_new_enough() {
        let status = ContainerEngineStatus {
            state: EngineState::TooOld,
            version: Some(version.to_string()),
            sentence: Some(too_old(version)),
            ..ContainerEngineStatus::default()
        };
        return EngineAnswer::of_run(path, status);
    }
    // A name that is not valid (`--help`, from a hand-edited store) never
    // reaches the engine as an argument: its image is missing, unasked.
    let present = if is_valid_image_name(image) {
        let inspect_args = ["image", "inspect", "--format", "{{.Id}}", image];
        match run_engine(&path, &inspect_args, timeout, snapshot).await {
            Ok(inspected) => inspected.success,
            Err(_) => return not_running(path),
        }
    } else {
        false
    };
    let image = if present {
        ImageStatus {
            name: image.to_owned(),
            state: ImageState::Present,
            sentence: None,
        }
    } else {
        ImageStatus {
            name: image.to_owned(),
            state: ImageState::Missing,
            sentence: Some(image_missing(image)),
        }
    };
    let status = ContainerEngineStatus {
        state: EngineState::Ready,
        version: Some(version.to_string()),
        image: Some(image),
        ..ContainerEngineStatus::default()
    };
    EngineAnswer::of_run(path, status)
}

fn not_running(file: PathBuf) -> EngineAnswer {
    let status = ContainerEngineStatus {
        state: EngineState::NotRunning,
        sentence: Some(NOT_RUNNING.to_owned()),
        ..ContainerEngineStatus::default()
    };
    EngineAnswer::of_run(file, status)
}

/// What a run of the engine gave: whether it exited 0, and at most
/// [`OUTPUT_MAX`] bytes of its standard output.
struct Ran {
    success: bool,
    stdout: Vec<u8>,
}

enum RunFailed {
    /// The file could not be started.
    Start,
    /// No answer in the time given; the process group was stopped.
    TimedOut,
}

/// Runs `file` with `args` and the engine's environment: no standard input,
/// standard output read (at most [`OUTPUT_MAX`] bytes kept), standard error
/// never read, in a process group of its own that is stopped and killed when
/// `timeout` is up.
async fn run_engine(
    file: &Path,
    args: &[&str],
    timeout: Duration,
    snapshot: &[(OsString, OsString)],
) -> Result<Ran, RunFailed> {
    let mut cmd = Command::new(file);
    cmd.args(args);
    set_engine_env_from(&mut cmd, snapshot.iter().cloned());
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|_| RunFailed::Start)?;
    // After the child, so it is dropped first.
    let mut group = GroupKiller::of(child.id());
    let stdout = child.stdout.take();
    match tokio::time::timeout(timeout, finish(&mut child, stdout)).await {
        Ok(ran) => {
            group.disarm();
            Ok(ran)
        }
        Err(_) => {
            group.stop().await;
            Err(RunFailed::TimedOut)
        }
    }
}

/// Reads the engine's standard output and waits for it to end.
async fn finish(child: &mut Child, stdout: Option<ChildStdout>) -> Ran {
    let (stdout, status) = tokio::join!(read_capped(stdout), child.wait());
    // A wait that fails reads as "did not exit 0" on purpose: `not_running`.
    Ran {
        success: status.is_ok_and(|status| status.success()),
        stdout,
    }
}

/// The first [`OUTPUT_MAX`] bytes of `stdout`; the rest is read and dropped,
/// so an engine that prints more never blocks on a full pipe.
async fn read_capped(stdout: Option<ChildStdout>) -> Vec<u8> {
    let Some(stdout) = stdout else {
        return Vec::new();
    };
    let mut head = stdout.take(OUTPUT_MAX);
    let mut kept = Vec::new();
    // A read that fails keeps what was read.
    let _ = head.read_to_end(&mut kept).await;
    let mut rest = head.into_inner();
    let _ = tokio::io::copy(&mut rest, &mut tokio::io::sink()).await;
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_s_version_texts() {
        let v = |major, minor, patch| {
            Some(EngineVersion {
                major,
                minor,
                patch,
            })
        };
        for (printed, read) in [
            ("27.3.1\n", v(27, 3, 1)),
            ("27.3.1", v(27, 3, 1)),
            ("  27.3.1  \n", v(27, 3, 1)),
            ("19.03.12\n", v(19, 3, 12)),
            ("20.10.24+dfsg1\n", v(20, 10, 24)),
            ("28.0.0-rc.1\n", v(28, 0, 0)),
            ("20.10\n", v(20, 10, 0)),
            ("1.2.3.4\n", v(1, 2, 3)),
            ("27.3.1\n26.1.0\n", v(27, 3, 1)),
            ("", None),
            ("\n", None),
            ("v27.3.1\n", None),
            ("27\n", None),
            ("27.\n", None),
            ("27.x.1\n", None),
            ("Cannot connect\n", None),
            ("99999999999.1.1\n", None),
            ("\n27.3.1\n", None),
        ] {
            assert_eq!(read_version(printed.as_bytes()), read, "{printed:?}");
        }
        assert_eq!(read_version(&[0xff, b'2', b'7']), None);
        assert_eq!(
            EngineVersion {
                major: 19,
                minor: 3,
                patch: 12
            }
            .to_string(),
            "19.3.12"
        );
        assert!(EngineVersion {
            major: 20,
            minor: 10,
            patch: 0
        }
        .is_new_enough());
        assert!(EngineVersion {
            major: 21,
            minor: 0,
            patch: 0
        }
        .is_new_enough());
        assert!(!EngineVersion {
            major: 20,
            minor: 9,
            patch: 99
        }
        .is_new_enough());
        assert!(!EngineVersion {
            major: 19,
            minor: 3,
            patch: 12
        }
        .is_new_enough());
        assert_eq!(
            too_old(EngineVersion {
                major: 19,
                minor: 3,
                patch: 0
            }),
            "Docker 19.3.0 is older than SmithAgents needs (20.10 or later)."
        );
        assert_eq!(
            file_unusable(Path::new("/path/to/docker")),
            "The Docker program --docker-bin gives (/path/to/docker) is not a file that can be run. Start the daemon with another --docker-bin."
        );
        assert_eq!(
            image_missing("smithagents-agent:1"),
            "The image smithagents-agent:1 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program."
        );
    }
}
