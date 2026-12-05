//! The pinned mise and the installer that places it.
//!
//! mise is what installs a plugin's commands. When an install finds none, the
//! daemon installs this one release, whose size and SHA-256 are written here
//! and reviewed: nothing is fetched at run time to decide what is trusted.
//! [`MiseInstaller::install`] downloads it, checks it, places it as one file,
//! `~/.local/bin/mise` of the home it was given, and proves it runs. It never
//! replaces, removes, lists or changes anything that is not its own.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rand::rngs::SysRng;
use rand::TryRng;
use reqwest::redirect::Policy;
use reqwest::Url;
use sha2::{Digest, Sha256};
use smithagents_core::plugin::MISE_INSTALL_STARTED;
use tokio::io::{AsyncWrite, AsyncWriteExt};

#[cfg(unix)]
use crate::commands::effective_uid;
use crate::commands::CHECK_ENV;
use crate::commands::{command_at, first_version, folder_is_trusted};
use crate::http::USER_AGENT;
use crate::secrets::{run_command, FirstLine, MiseInstalls, RunError};

/// The longest the download may take: the request, its redirects and the
/// body.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The longest the proof's `mise --version` may run, where every other check
/// has 10 s. The first run of a new program of 144 to 175 MB can take many
/// seconds on macOS, which checks a new file on its first run, and a proof
/// cut short removes a mise that works and says it does not run on this
/// runtime. A mise that answers takes milliseconds, so the minute costs
/// nothing then.
const PROOF_TIMEOUT: Duration = Duration::from_secs(60);
/// The most redirects the download follows.
const MAX_REDIRECTS: usize = 10;
/// How long the proof waits before it is tried once more.
const PROOF_RETRY: Duration = Duration::from_millis(100);

/// The mise this daemon installs when none is found. Changing it is a
/// change of these constants, reviewed: nothing is fetched at run time to
/// decide what is trusted.
pub const MISE_VERSION: &str = "2026.11.9";
pub const MISE_DOWNLOAD_BASE: &str = "https://github.com/jdx/mise/releases/download";
/// Where mise goes, as every sentence, log line and answer names it: never
/// the expanded home.
pub const MISE_PLACE: &str = "~/.local/bin/mise";

/// One file of mise's release, for one kind of machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MiseRelease {
    /// The daemon's own build, `<target_os>-<target_arch>` ([`build_target`]).
    pub target: &'static str,
    /// The release's file for that target, `mise-v<version>-<platform>`.
    pub file: &'static str,
    /// Its size in bytes, as the release page lists it: the most a download reads.
    pub size: u64,
    /// Its SHA-256 in lowercase hex, copied from the release's `SHASUMS256.txt`.
    pub sha256: &'static str,
}

pub const MISE_RELEASES: [MiseRelease; 4] = [
    MiseRelease {
        target: "macos-aarch64",
        file: "mise-v2026.11.9-macos-arm64",
        size: 144_259_776,
        sha256: "f3bb0e8cbe0217a0b52444ecc0042364563ddd1de0490313bb7e702ecab41a14",
    },
    MiseRelease {
        target: "macos-x86_64",
        file: "mise-v2026.11.9-macos-x64",
        size: 174_502_480,
        sha256: "9ec18c3684856ee5973ede3ba4f22ca962d29965f812af7622fe06b6516adb1f",
    },
    MiseRelease {
        target: "linux-x86_64",
        file: "mise-v2026.11.9-linux-x64-musl",
        size: 161_246_480,
        sha256: "e55de2c37a08a9dfdb3ca95490f90f914b5ef362b62761f1bb2110e5d57210f7",
    },
    MiseRelease {
        target: "linux-aarch64",
        file: "mise-v2026.11.9-linux-arm64-musl",
        size: 157_295_320,
        sha256: "b15e52c9285a07854f4e81ec7e281625b56b0c23e4c0e8a553eb0e06fe4ae0a3",
    },
];

/// `<std::env::consts::OS>-<std::env::consts::ARCH>`: `macos-aarch64`.
pub fn build_target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Why mise could not be written to `~/.local/bin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WriteReason {
    #[error("permission denied")]
    PermissionDenied,
    #[error("no space left")]
    NoSpace,
    #[error("the daemon has no home folder")]
    NoHome,
    #[error("a file named mise is there that the daemon does not run")]
    NotOurs,
    /// A folder on the way to mise that the lookup's folder rule refuses,
    /// or one another user owns: which one.
    #[error("other users can write {0}")]
    OthersCanWrite(MiseFolder),
    #[error("a file system error")]
    FileSystem,
}

/// A folder on the way to mise, as a sentence names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MiseFolder {
    #[error("the home folder")]
    Home,
    #[error("~/.local")]
    Local,
    #[error("~/.local/bin")]
    Bin,
}

/// What became of a placed file that did not prove itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unproved {
    /// This install removed it (or it was gone already).
    Removed,
    /// The file at the name is no longer the one this install placed (the
    /// check before the proof, the one before the retry, or the one before
    /// the removal said so): it was left as it is.
    /// A file gone before the proof ran is answered with this form too.
    Replaced,
    /// It does not run, and removing it failed: it is still there.
    NotRemoved,
}

impl Unproved {
    /// The word the install's log line names it by.
    fn word(self) -> &'static str {
        match self {
            Unproved::Removed => "removed",
            Unproved::Replaced => "replaced",
            Unproved::NotRemoved => "not_removed",
        }
    }
}

/// Why mise was not installed. Each `Display` is a fixed sentence: it quotes
/// nothing the server sent or mise printed, and names no path but
/// `~/.local`, `~/.local/bin` and, to be removed, `~/.local/bin/mise`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MiseInstallError {
    /// This kind of machine has no row in the table. Never answered: the
    /// finder turns it into `MiseMissing`.
    NoRelease,
    /// The download's answer was not a success (a redirect not followed
    /// among them).
    Status(u16),
    Connection,
    TimedOut,
    TooLarge,
    Checksum,
    Write(WriteReason),
    /// The placed file did not prove itself; what became of it, which its
    /// sentence says.
    Proof(Unproved),
}

impl fmt::Display for MiseInstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = MISE_VERSION;
        match self {
            MiseInstallError::NoRelease => write!(
                f,
                "SmithAgents has no mise for this kind of machine ({} {})",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            MiseInstallError::Status(status) => write!(
                f,
                "mise {v} could not be downloaded (HTTP status {status}); nothing was installed"
            ),
            MiseInstallError::Connection => write!(
                f,
                "mise {v} could not be downloaded (the connection failed); nothing was installed"
            ),
            MiseInstallError::TimedOut => write!(
                f,
                "mise {v} could not be downloaded within 10 minutes; nothing was installed"
            ),
            MiseInstallError::TooLarge => write!(
                f,
                "mise {v} could not be downloaded: it was larger than the file mise published; nothing was installed"
            ),
            MiseInstallError::Checksum => write!(
                f,
                "the mise {v} that was downloaded is not the file mise published (its SHA-256 differs), so it was deleted; nothing was installed"
            ),
            MiseInstallError::Write(reason) => write!(
                f,
                "mise could not be written to ~/.local/bin ({reason}); nothing was installed"
            ),
            MiseInstallError::Proof(Unproved::Removed) => write!(
                f,
                "mise {v} was written to ~/.local/bin but does not run on this runtime, so it was removed; nothing was installed"
            ),
            MiseInstallError::Proof(Unproved::Replaced) => write!(
                f,
                "mise {v} was written to ~/.local/bin, but the file there now is not the one SmithAgents placed, so it was left as it is; nothing was installed"
            ),
            MiseInstallError::Proof(Unproved::NotRemoved) => write!(
                f,
                "mise {v} was written to ~/.local/bin but does not run on this runtime, and it could not be removed; remove ~/.local/bin/mise before installing again"
            ),
        }
    }
}

/// Where mise comes from and the home it goes into. Its `Debug` names no
/// path.
#[derive(Clone)]
pub struct MiseInstaller {
    /// The address releases come from; `None` for [`MiseInstaller::none`].
    base: Option<String>,
    releases: Vec<MiseRelease>,
    home: Option<PathBuf>,
    /// Whether its install logs `MISE_INSTALL_STARTED`: true for `published` only.
    announce: bool,
    /// Whether HTTP redirects to `base`'s own origin are permitted (test loopback only).
    allow_http: bool,
}

impl Default for MiseInstaller {
    fn default() -> Self {
        MiseInstaller::none()
    }
}

impl fmt::Debug for MiseInstaller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let source = if self.announce {
            "published"
        } else if self.base.is_some() {
            "loopback"
        } else {
            "none"
        };
        f.debug_struct("MiseInstaller")
            .field("source", &source)
            .field("releases", &self.releases.len())
            .field("home", &if self.home.is_some() { "given" } else { "none" })
            .finish()
    }
}

impl MiseInstaller {
    /// Installs no mise anywhere: no release and no home. The default of the
    /// plugin manager's configuration, so a test that gives none can never
    /// download or write.
    pub fn none() -> MiseInstaller {
        MiseInstaller {
            base: None,
            releases: Vec::new(),
            home: None,
            announce: false,
            allow_http: false,
        }
    }

    /// The daemon's: `MISE_DOWNLOAD_BASE`, `MISE_RELEASES`, and the home of
    /// the user the daemon runs as (`None` when it has none). The only
    /// installer that logs `MISE_INSTALL_STARTED`.
    pub fn published(home: Option<PathBuf>) -> MiseInstaller {
        MiseInstaller {
            base: Some(MISE_DOWNLOAD_BASE.to_owned()),
            releases: MISE_RELEASES.to_vec(),
            home,
            announce: true,
            allow_http: false,
        }
    }

    /// A test's: its loopback stand-in at `http://127.0.0.1:<port>`, its own
    /// table, its own home.
    pub fn loopback(port: u16, releases: Vec<MiseRelease>, home: PathBuf) -> MiseInstaller {
        MiseInstaller {
            base: Some(format!("http://127.0.0.1:{port}")),
            releases,
            home: Some(home),
            announce: false,
            allow_http: true,
        }
    }

    /// The table's release for this build's machine ([`build_target`]).
    pub fn release(&self) -> Option<&MiseRelease> {
        let target = build_target();
        self.releases.iter().find(|r| r.target == target)
    }

    /// `<home>/.local/bin/mise`; `None` without a home.
    pub fn destination(&self) -> Option<PathBuf> {
        self.home.as_deref().map(mise_in)
    }

    /// `<base>/v<MISE_VERSION>/<file>` of this machine's release.
    pub fn url(&self) -> Option<String> {
        let base = self.base.as_ref()?;
        let release = self.release()?;
        Some(format!("{base}/v{MISE_VERSION}/{}", release.file))
    }

    /// The home's check, step 3 of [`Self::install`]: a home given, an
    /// absolute path, a folder, owned by the daemon's effective user. The
    /// home when it passes; else `None`, which the install and
    /// [`Self::check_destination`] answer `Write(NoHome)`. Reads metadata
    /// only.
    fn checked_home(&self) -> Option<&Path> {
        // A relative one would be read against the daemon's working folder.
        let home = self.home.as_deref().filter(|home| home.is_absolute())?;
        #[cfg(unix)]
        let ours = own_home(home, effective_uid());
        #[cfg(not(unix))]
        let ours = home.is_dir();
        ours.then_some(home)
    }

    /// Installs mise for the daemon's user and answers where it is
    /// (`<home>/.local/bin/mise`). Run only when an install found no mise.
    ///
    /// In this order: this machine's release (else `NoRelease`, and nothing
    /// is logged); the published installer's `MISE_INSTALL_STARTED`; the
    /// home; anything named `mise` already there (left exactly as it is);
    /// the folder's rule for the home, then `~/.local` and `~/.local/bin`,
    /// each made when missing and held to the same rule; the `.part` file;
    /// the download, its SHA-256 and its mode; its name, by a hard link that
    /// never replaces anything; the proof. Everything that can fail without
    /// the network comes before the download, so a blocked destination costs
    /// none.
    /// A failure is logged at `warn` with its step (and an I/O error's
    /// kind), a success at `info`: never a path but `~/.local/bin`, an
    /// address, or anything the server sent or mise printed.
    pub async fn install(&self) -> Result<PathBuf, MiseInstallError> {
        let Some(release) = self.release().copied() else {
            return Err(MiseInstallError::NoRelease);
        };
        if self.announce {
            tracing::info!("{MISE_INSTALL_STARTED}");
        }
        match self.place(&release).await {
            Ok(mise) => {
                tracing::info!("mise {MISE_VERSION} was installed into ~/.local/bin");
                Ok(mise)
            }
            Err(failure) => {
                // A failed proof's line names what became of the file by a word.
                let proof = match failure.error {
                    MiseInstallError::Proof(form) => Some(form.word()),
                    _ => None,
                };
                tracing::warn!(
                    step = %failure.step,
                    kind = failure.kind.map(tracing::field::debug),
                    proof = proof.map(tracing::field::display),
                    "mise could not be installed into ~/.local/bin"
                );
                Err(failure.error)
            }
        }
    }

    /// What [`Self::install`] would answer before it asks the network, asked
    /// without making or writing anything (no folder, no `.part`, no log
    /// line): the same checks in the same order, by the same code. The
    /// home's (`Write(NoHome)`); anything named `mise` at
    /// `~/.local/bin/mise`, whatever it is (`Write(NotOurs)`); the folder's
    /// rule for the home, then for `~/.local` and `~/.local/bin` when
    /// something is there (`Write(OthersCanWrite(..))`, `Write(FileSystem)`
    /// for one that is not a folder), each as the install answers it. A
    /// folder that is not there passes: the install would make it, with mode
    /// 0755, and the folders after it. Last, the system is asked, with the
    /// daemon's user's effective rights (`faccessat` with `AT_EACCESS`),
    /// whether that user may write and search the folder the install would
    /// write into first (the parent of the first one missing, or
    /// `~/.local/bin`). It refuses (`Write(PermissionDenied)`) only when the
    /// system says the user may not: `EACCES` or `EROFS`. Any other answer (a
    /// kernel without the call, "not supported", "invalid", a sandbox's
    /// `EPERM`) means it cannot be told, and passes: the plan may promise
    /// more than the install delivers, never refuse what the install would
    /// do. Reads metadata only.
    ///
    /// What only writing can tell is the install's alone: no space left, a
    /// quota, what a sandbox refuses, and everything from the download on.
    pub fn check_destination(&self) -> Result<(), MiseInstallError> {
        let checked = || -> Result<(), Failure> {
            let home = self.first_checks()?;
            let local = home.join(".local");
            let mut deepest = home.to_path_buf();
            for (dir, which) in [
                (local.clone(), MiseFolder::Local),
                (local.join("bin"), MiseFolder::Bin),
            ] {
                // Not `metadata`: a folder that is not there is told from a
                // dangling link, which the folder's rule answers.
                match std::fs::symlink_metadata(&dir) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    // As the install's `make_folder` of it would fail.
                    Err(e) => return Err(Failure::io(&e, "folder")),
                    Ok(_) => check_folder(&dir, which)?,
                }
                deepest = dir;
            }
            may_write_in(&deepest)
        };
        checked().map_err(|failure| failure.error)
    }

    /// The install's checks before it makes anything, which read only: the
    /// home ([`Self::checked_home`]), anything named `mise` at
    /// `~/.local/bin/mise`, and the folder's rule for the home. The home,
    /// when they pass.
    fn first_checks(&self) -> Result<&Path, Failure> {
        let home = self.checked_home().ok_or(Failure::new(
            MiseInstallError::Write(WriteReason::NoHome),
            "home",
        ))?;

        // Anything named mise, whatever it is, is left exactly as it is.
        // Nothing in the folder is read but that one name.
        match std::fs::symlink_metadata(mise_in(home)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(Failure::new(
                    MiseInstallError::Write(WriteReason::NotOurs),
                    "write",
                ))
            }
            Err(e) => return Err(Failure::io(&e, "write")),
        }

        // Each folder on the way to mise, the home's own among them: another
        // user who could write one could swap what is in it.
        check_folder(home, MiseFolder::Home)?;
        Ok(home)
    }

    /// The install's steps from the home on.
    async fn place(&self, release: &MiseRelease) -> Result<PathBuf, Failure> {
        let home = self.first_checks()?;
        let local = home.join(".local");
        let folder = local.join("bin");
        let mise = mise_in(home);
        let not_ours = MiseInstallError::Write(WriteReason::NotOurs);

        for (dir, which) in [(&local, MiseFolder::Local), (&folder, MiseFolder::Bin)] {
            make_folder(dir).map_err(|e| Failure::io(&e, "folder"))?;
            check_folder(dir, which)?;
        }

        let (file, mut part) = PartFile::create(&folder)
            .await
            .map_err(|e| Failure::io(&e, "write"))?;
        let (size, digest) = self.fetch(file, release).await?;
        part.set_verified(size, digest);

        // The name, given only to the file that was verified: a link never
        // replaces anything, so a mise that appeared meanwhile is left as it
        // is.
        if !part.id.is_at(&part.path) {
            return Err(Failure::new(
                MiseInstallError::Write(WriteReason::FileSystem),
                "write",
            ));
        }
        match std::fs::hard_link(&part.path, &mise) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(Failure {
                    error: not_ours,
                    step: "write",
                    kind: Some(e.kind()),
                })
            }
            Err(e) => return Err(Failure::io(&e, "write")),
        }
        // Should the `.part` name stay, the guard tries once more when it is
        // dropped: that name is only a second name of the same file.
        if part.remove() {
            part.placed();
        }

        // What is run is the file that was verified, and only it is removed:
        // each follows, by a moment, its check that the name is still that
        // file, and in that moment the file could be swapped (the risk that
        // remains, written below).
        #[cfg(unix)]
        let ours = || placed_is_ours(&mise, &part.id, effective_uid());
        #[cfg(not(unix))]
        let ours = || placed_is_ours(&mise, &part.id);
        let unproved = |form, kind| Failure {
            error: MiseInstallError::Proof(form),
            step: "proof",
            kind,
        };
        // What remains (the plan's Decision 9): in a `~/.local/bin` its group
        // can write, which the folder rule accepts when the user or root owns
        // it (a private group and umask 002), a member of that group can
        // still swap `mise` in the moment between this last check and the
        // proof's run of it by its name. Closing that would need running the
        // file through its handle, which the built runner does not do.
        // `CommandFinder::install_all` runs this path once more, as `mise
        // use`, with no check in between: the same remaining risk.
        if !ours() {
            return Err(unproved(Unproved::Replaced, None));
        }
        match prove(&mise, &ours).await {
            Ok(()) => Ok(mise),
            Err(Unrun::Replaced) => Err(unproved(Unproved::Replaced, None)),
            Err(Unrun::Failed(kind)) => {
                // Its own file only: the next lookup must not find a mise
                // that does not run.
                let form = if !ours() {
                    if gone(&mise) {
                        Unproved::Removed
                    } else {
                        Unproved::Replaced
                    }
                } else {
                    match std::fs::remove_file(&mise) {
                        Ok(()) => Unproved::Removed,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => Unproved::Removed,
                        Err(_) => Unproved::NotRemoved,
                    }
                };
                Err(unproved(form, kind))
            }
        }
    }

    /// The download into `file`, its SHA-256, then its mode through the same
    /// handle (an `fchmod`: the mode goes to the file that was checked, not
    /// to whatever its name holds). `file` is closed when this returns,
    /// whatever the answer: Linux refuses to run a file still open for
    /// writing.
    async fn fetch(
        &self,
        mut file: tokio::fs::File,
        release: &MiseRelease,
    ) -> Result<(u64, [u8; 32]), Failure> {
        let (size, digest, sha256) =
            tokio::time::timeout(DOWNLOAD_TIMEOUT, self.download(&mut file, release))
                .await
                .map_err(|_| Failure::new(MiseInstallError::TimedOut, "download"))??;
        if sha256 != release.sha256 {
            return Err(Failure::new(MiseInstallError::Checksum, "checksum"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o755))
                .await
                .map_err(|e| Failure::io(&e, "write"))?;
        }
        drop(file);
        Ok((size, digest))
    }

    /// `GET <url>` with no credential, no cookie and no proxy, its redirects
    /// followed as [`follows`] says; the body copied into `file` (at most
    /// the release's size) and synced. Answers the body's size, digest, and hex SHA-256.
    async fn download(
        &self,
        file: &mut tokio::fs::File,
        release: &MiseRelease,
    ) -> Result<(u64, [u8; 32], String), Failure> {
        // A request's error holds the address: it is never logged.
        let failed = || Failure::new(MiseInstallError::Connection, "download");
        let (Some(base), Some(url)) = (self.base.as_deref(), self.url()) else {
            return Err(failed());
        };
        let base = Url::parse(base).map_err(|_| failed())?;
        let allow_http = self.allow_http;
        let mut builder = reqwest::Client::builder()
            .redirect(Policy::custom(move |attempt| {
                // `previous` holds the first address, then each one followed.
                let followed = attempt.previous().len().saturating_sub(1);
                if follows(&base, attempt.url(), followed, allow_http) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .no_proxy()
            // Keep release downloads raw-bytes/identity even when other
            // workspace crates enable reqwest decompression features.
            .no_gzip()
            .no_zstd()
            .no_brotli()
            .no_deflate()
            .user_agent(USER_AGENT);
        if !allow_http {
            builder = builder.dns_resolver(std::sync::Arc::new(crate::http::PublicOnly));
        }
        let client = builder.build().map_err(|_| failed())?;
        let mut response = client.get(url).send().await.map_err(|_| failed())?;
        let status = response.status();
        if !status.is_success() {
            return Err(Failure::new(
                MiseInstallError::Status(status.as_u16()),
                "download",
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > release.size)
        {
            return Err(Failure::new(MiseInstallError::TooLarge, "download"));
        }
        let (size, digest, sha256) = copy_checked(&mut response, file, release.size).await?;
        file.sync_all()
            .await
            .map_err(|e| Failure::io(&e, "write"))?;
        Ok((size, digest, sha256))
    }
}

/// A failed step of an install: its answer, and what its log line says.
#[derive(Debug)]
struct Failure {
    error: MiseInstallError,
    /// `home`, `folder`, `download`, `checksum`, `write` or `proof`.
    step: &'static str,
    /// An I/O error's kind: its message may name a path, so only the kind is
    /// logged.
    kind: Option<io::ErrorKind>,
}

impl Failure {
    fn new(error: MiseInstallError, step: &'static str) -> Failure {
        Failure {
            error,
            step,
            kind: None,
        }
    }

    /// A write that failed, said by its kind.
    fn io(e: &io::Error, step: &'static str) -> Failure {
        Failure {
            error: MiseInstallError::Write(write_reason(e)),
            step,
            kind: Some(e.kind()),
        }
    }
}

/// Whether `host` is an allowed GitHub release CDN domain (`github.com` or
/// `*.githubusercontent.com`).
fn allowed_release_host(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    !crate::http::is_ip_host(host)
        && (host.eq_ignore_ascii_case("github.com")
            || (host.len() > ".githubusercontent.com".len()
                && host.as_bytes()[host.len() - ".githubusercontent.com".len()..]
                    .eq_ignore_ascii_case(b".githubusercontent.com")))
}

/// Whether the download follows a redirect to `to` after `followed` others:
/// at most 10; in production (`!allow_http`), strictly HTTPS:443 with no
/// userinfo on `github.com` or `*.githubusercontent.com`.
fn follows(base: &Url, to: &Url, followed: usize, allow_http: bool) -> bool {
    if followed >= MAX_REDIRECTS {
        return false;
    }
    if allow_http && to.origin() == base.origin() {
        return true;
    }
    to.scheme() == "https"
        && to.port_or_known_default() == Some(443)
        && to.username().is_empty()
        && to.password().is_none()
        && to.host_str().is_some_and(allowed_release_host)
}

/// What a person is told of an I/O error.
fn write_reason(e: &io::Error) -> WriteReason {
    use io::ErrorKind as K;
    match e.kind() {
        K::PermissionDenied | K::ReadOnlyFilesystem => WriteReason::PermissionDenied,
        K::StorageFull | K::QuotaExceeded | K::FileTooLarge => WriteReason::NoSpace,
        _ => WriteReason::FileSystem,
    }
}

/// `<home>/.local/bin/mise`: where mise goes in `home` ([`MISE_PLACE`]),
/// built here alone.
fn mise_in(home: &Path) -> PathBuf {
    home.join(".local").join("bin").join("mise")
}

/// Whether `home` (links followed) is a folder `uid` owns: a daemon run as
/// root under another user's `HOME` writes nothing into that user's home.
#[cfg(unix)]
fn own_home(home: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(home).is_ok_and(|meta| meta.is_dir() && meta.uid() == uid)
}

/// Whether the daemon's user may make a name in `folder` (links followed):
/// write and search it, by its effective user and group (`faccessat` with
/// `AT_EACCESS`), as its `mkdir` or `.part` would need. A refusal is the
/// error the write would answer: `PermissionDenied` for a folder it cannot
/// write and for a read-only mount, and only when the system says the user
/// may not ([`access_refusal`]). Writes nothing.
#[cfg(unix)]
fn may_write_in(folder: &Path) -> Result<(), Failure> {
    use rustix::fs::{accessat, Access, AtFlags, CWD};
    match accessat(
        CWD,
        folder,
        Access::WRITE_OK | Access::EXEC_OK,
        AtFlags::EACCESS,
    ) {
        Err(errno) if access_refusal(errno) => Err(Failure::io(&io::Error::from(errno), "write")),
        _ => Ok(()),
    }
}

/// Whether the system's answer to the access question says the user may not:
/// `EACCES` and `EROFS`. Every other error cannot be told, and passes.
#[cfg(unix)]
fn access_refusal(errno: rustix::io::Errno) -> bool {
    use rustix::io::Errno;
    errno == Errno::ACCESS || errno == Errno::ROFS
}

/// No permission bits to ask here: the install answers.
#[cfg(not(unix))]
fn may_write_in(_: &Path) -> Result<(), Failure> {
    Ok(())
}

/// One of `~/.local` and `~/.local/bin`: made with mode 0755 when missing,
/// then set to 0755 (to undo a stricter umask; made at 0755, it is never
/// wider for a moment) through a handle that follows no link
/// ([`set_folder_mode`]). One already there, a link to a folder among them,
/// is left exactly as it is.
fn make_folder(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let made = {
        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
        builder.create(dir)
    };
    #[cfg(not(unix))]
    let made = std::fs::DirBuilder::new().create(dir);
    match made {
        Ok(()) => set_folder_mode(dir),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// Mode 0755 for the folder this install just made at `dir`, set through a
/// handle opened on that name without following a link (`O_DIRECTORY |
/// O_NOFOLLOW`), never by path: should another user have swapped the folder
/// for a link meanwhile, the open fails and nothing the link names is
/// changed.
#[cfg(unix)]
fn set_folder_mode(dir: &Path) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags};
    let folder = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::fs::fchmod(&folder, Mode::from_raw_mode(0o755))?;
    Ok(())
}

/// No modes here.
#[cfg(not(unix))]
fn set_folder_mode(_: &Path) -> io::Result<()> {
    Ok(())
}

/// A folder on the way to mise (the home, `~/.local`, `~/.local/bin`),
/// links followed, must be a folder (else `FileSystem`: a file, a dangling
/// link) that the daemon's user or root owns and the lookup's folder rule
/// accepts (else `OthersCanWrite`, naming `which`): writable by no other
/// user, and by its group only when the user or root owns it. So no other
/// user can swap what is placed in it, and the next lookup finds it. What
/// the rule does not close: a folder its group can write is accepted when
/// the user or root owns it (a private group and umask 002), so a member of
/// that group can still swap what is in it (the window written beside the
/// proof).
fn check_folder(folder: &Path, which: MiseFolder) -> Result<(), Failure> {
    let no_folder = MiseInstallError::Write(WriteReason::FileSystem);
    let meta = match std::fs::metadata(folder) {
        Ok(meta) if meta.is_dir() => meta,
        Ok(_) => return Err(Failure::new(no_folder, "folder")),
        Err(e) => {
            return Err(Failure {
                error: no_folder,
                step: "folder",
                kind: Some(e.kind()),
            })
        }
    };
    #[cfg(unix)]
    let owned = {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == 0 || meta.uid() == effective_uid()
    };
    #[cfg(not(unix))]
    let owned = {
        let _ = meta;
        true
    };
    if !owned || !folder_is_trusted(folder) {
        return Err(Failure::new(
            MiseInstallError::Write(WriteReason::OthersCanWrite(which)),
            "folder",
        ));
    }
    Ok(())
}

/// Size + SHA-256 identity used for non-Unix `Placed` verification and
/// tested directly across all platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(unix, allow(dead_code))]
struct DigestPlaced {
    size: u64,
    sha256: [u8; 32],
}

#[cfg_attr(unix, allow(dead_code))]
impl DigestPlaced {
    const EMPTY: Self = Self {
        size: 0,
        // SHA-256("")
        sha256: [
            0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f,
            0xb9, 0x24, 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b,
            0x78, 0x52, 0xb8, 0x55,
        ],
    };

    fn is_at(&self, path: &Path) -> bool {
        use std::io::Read;
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return false;
        };
        if !meta.is_file() || meta.len() != self.size {
            return false;
        }
        let Ok(mut file) = std::fs::File::open(path) else {
            return false;
        };
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 8192];
        let mut total = 0u64;
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    total = total.saturating_add(n as u64);
                    if total > self.size {
                        return false;
                    }
                    hasher.update(&buf[..n]);
                }
                Err(_) => return false,
            }
        }
        let digest: [u8; 32] = hasher.finalize().into();
        total == self.size && digest == self.sha256
    }
}

/// A file as the system knows it, whatever its name: its device and inode on
/// Unix, or its verified size + SHA-256 digest on non-Unix platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placed {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    digest: DigestPlaced,
}

impl Placed {
    #[cfg(unix)]
    fn of(meta: &std::fs::Metadata) -> Placed {
        use std::os::unix::fs::MetadataExt;
        Placed {
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }

    #[cfg(not(unix))]
    fn empty() -> Placed {
        Placed {
            digest: DigestPlaced::EMPTY,
        }
    }

    #[cfg(unix)]
    fn is_at(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_file() && Placed::of(&meta) == *self)
    }

    #[cfg(not(unix))]
    fn is_at(&self, path: &Path) -> bool {
        self.digest.is_at(path)
    }
}

/// The guard of the `.part` file. It keeps only its name, device and inode:
/// the file's handle is closed apart, before anything links or runs it.
/// Dropped before it was placed, it removes the `.part` name, and only while
/// that name is still the file it made.
struct PartFile {
    path: PathBuf,
    id: Placed,
    placed: bool,
}

impl PartFile {
    /// `.mise-<16 lowercase hex digits>.part` in `folder` (eight bytes from
    /// the operating system's CSPRNG), made new with mode 0600; its device
    /// and inode read from its handle at once.
    async fn create(folder: &Path) -> io::Result<(tokio::fs::File, PartFile)> {
        let mut random = [0u8; 8];
        SysRng
            .try_fill_bytes(&mut random)
            .map_err(io::Error::other)?;
        let path = folder.join(format!(".mise-{}.part", hex(&random)));
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let file = options.open(&path).await?;
        // Should the handle's own metadata fail, there is nothing to compare
        // a name with, so the (empty) `.part` is left rather than removed by
        // name.
        #[cfg(unix)]
        let id = Placed::of(&file.metadata().await?);
        #[cfg(not(unix))]
        let id = {
            let _ = &file;
            Placed::empty()
        };
        let part = PartFile {
            path,
            id,
            placed: false,
        };
        Ok((file, part))
    }

    /// Updates non-Unix identity with the verified download size and SHA-256.
    fn set_verified(&mut self, size: u64, sha256: [u8; 32]) {
        #[cfg(unix)]
        let _ = (size, sha256);
        #[cfg(not(unix))]
        {
            self.id = Placed {
                digest: DigestPlaced { size, sha256 },
            };
        }
    }

    /// The file has its name `mise`: the guard removes nothing any more.
    fn placed(&mut self) {
        self.placed = true;
    }

    /// Removes the `.part` name while it is still this file; whether it did.
    fn remove(&self) -> bool {
        self.id.is_at(&self.path) && std::fs::remove_file(&self.path).is_ok()
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if !self.placed {
            self.remove();
        }
    }
}

/// A body read piece by piece: the response in the daemon, a list of pieces
/// in a unit test.
trait Chunks {
    /// The next piece; `None` at the body's end.
    async fn next_chunk(&mut self) -> Result<Option<impl AsRef<[u8]>>, Failure>;
}

impl Chunks for reqwest::Response {
    async fn next_chunk(&mut self) -> Result<Option<impl AsRef<[u8]>>, Failure> {
        // Its error holds the address: it is never logged.
        self.chunk()
            .await
            .map_err(|_| Failure::new(MiseInstallError::Connection, "download"))
    }
}

/// Copies `body` into `out` and answers its SHA-256 in lowercase hex:
/// `TooLarge` as soon as more than `size` bytes came, before they are
/// written. `out` is flushed, so a write that failed is answered here.
async fn copy_checked(
    body: &mut impl Chunks,
    out: &mut (impl AsyncWrite + Unpin),
    size: u64,
) -> Result<(u64, [u8; 32], String), Failure> {
    let mut sha256 = Sha256::new();
    let mut copied: u64 = 0;
    while let Some(chunk) = body.next_chunk().await? {
        let chunk = chunk.as_ref();
        copied = copied.saturating_add(chunk.len() as u64);
        if copied > size {
            return Err(Failure::new(MiseInstallError::TooLarge, "download"));
        }
        out.write_all(chunk)
            .await
            .map_err(|e| Failure::io(&e, "write"))?;
        sha256.update(chunk);
    }
    out.flush().await.map_err(|e| Failure::io(&e, "write"))?;
    let digest: [u8; 32] = sha256.finalize().into();
    Ok((copied, digest, hex(&digest)))
}

/// Lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The name `path` itself is a regular file (not a link), the very file
/// this install verified (`placed`), owned by `uid`, mode 0755.
#[cfg(unix)]
fn placed_is_ours(path: &Path, placed: &Placed, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file()
            && Placed::of(&meta) == *placed
            && meta.uid() == uid
            && meta.mode() & 0o7777 == 0o755
    })
}

#[cfg(not(unix))]
fn placed_is_ours(path: &Path, placed: &Placed) -> bool {
    placed.is_at(path)
}

/// `mise --version` of the placed file, with `MISE_DISABLE_UPDATE_WARNING=1`
/// (so it neither asks the network for its releases nor prints update
/// warnings) and the other variables every check gives ([`CHECK_ENV`]),
/// for at most [`PROOF_TIMEOUT`], its standard output's first line only:
/// its first version must be `MISE_VERSION`. Else `Err`, with an I/O error's
/// kind when it could not start or be followed. `ours` is asked again
/// before it is tried once more ([`proved`]).
async fn prove(mise: &Path, ours: impl Fn() -> bool) -> Result<(), Unrun> {
    let run = || {
        run_command(
            command_at(mise, &["--version".to_string()]),
            &[],
            &CHECK_ENV,
            &[],
            PROOF_TIMEOUT,
            FirstLine,
            MiseInstalls::Never,
        )
    };
    proved(run, ours).await
}

/// Why the proof did not pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unrun {
    /// It did not prove itself: an I/O error's kind when it could not start
    /// or be followed.
    Failed(Option<io::ErrorKind>),
    /// Before its retry, the file at the name was no longer the one this
    /// install placed: it was not run again.
    Replaced,
}

/// The proof's rule, given its run: tried once more only after "text file
/// busy" ([`proof_retries`]), after a pause and only while `ours()` still
/// holds (the file at the name is still the one this install placed); else
/// `Unrun::Replaced`, and it is not run again.
async fn proved<R, F>(mut run: R, ours: impl Fn() -> bool) -> Result<(), Unrun>
where
    R: FnMut() -> F,
    F: std::future::Future<Output = Result<Option<String>, RunError>>,
{
    let mut answer = run().await;
    if answer.as_ref().is_err_and(proof_retries) {
        tokio::time::sleep(PROOF_RETRY).await;
        if !ours() {
            return Err(Unrun::Replaced);
        }
        answer = run().await;
    }
    match answer {
        Ok(Some(line)) if first_version(&line).is_some_and(|v| v.to_string() == MISE_VERSION) => {
            Ok(())
        }
        Err(RunError::Spawn(e) | RunError::Lost(e)) => Err(Unrun::Failed(Some(e.kind()))),
        Ok(_) | Err(RunError::Timeout | RunError::TooMuchOutput { .. } | RunError::Status(_)) => {
            Err(Unrun::Failed(None))
        }
    }
}

/// Whether the name `path` itself is gone (a link is not followed).
fn gone(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Whether a proof that could not start is tried once more: only after
/// "text file busy", when a fork in another of the daemon's threads still
/// held the file open for writing for a moment.
fn proof_retries(err: &RunError) -> bool {
    matches!(err, RunError::Spawn(e) if e.kind() == io::ErrorKind::ExecutableFileBusy)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn the_pinned_release_is_named_as_mise_names_its_files() {
        assert_eq!(MISE_VERSION, "2026.11.9");
        assert!(semver::Version::parse(MISE_VERSION).is_ok());
        assert_eq!(
            MISE_DOWNLOAD_BASE,
            "https://github.com/jdx/mise/releases/download"
        );
        let named: Vec<(&str, String)> = MISE_RELEASES
            .iter()
            .map(|r| (r.target, r.file.to_owned()))
            .collect();
        assert_eq!(
            named,
            [
                ("macos-aarch64", format!("mise-v{MISE_VERSION}-macos-arm64")),
                ("macos-x86_64", format!("mise-v{MISE_VERSION}-macos-x64")),
                (
                    "linux-x86_64",
                    format!("mise-v{MISE_VERSION}-linux-x64-musl")
                ),
                (
                    "linux-aarch64",
                    format!("mise-v{MISE_VERSION}-linux-arm64-musl")
                ),
            ]
        );
        for r in MISE_RELEASES {
            assert_eq!(r.sha256.len(), 64, "{}", r.file);
            assert!(
                r.sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{}",
                r.file
            );
            assert!((100_000_000..300_000_000).contains(&r.size), "{}", r.file);
        }
        assert_eq!(MISE_PLACE, "~/.local/bin/mise");
    }

    #[test]
    fn the_pinned_rows_are_the_published_ones() {
        let rows: Vec<(&str, u64, &str)> = MISE_RELEASES
            .iter()
            .map(|r| (r.target, r.size, r.sha256))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "macos-aarch64",
                    144_259_776,
                    "f3bb0e8cbe0217a0b52444ecc0042364563ddd1de0490313bb7e702ecab41a14"
                ),
                (
                    "macos-x86_64",
                    174_502_480,
                    "9ec18c3684856ee5973ede3ba4f22ca962d29965f812af7622fe06b6516adb1f"
                ),
                (
                    "linux-x86_64",
                    161_246_480,
                    "e55de2c37a08a9dfdb3ca95490f90f914b5ef362b62761f1bb2110e5d57210f7"
                ),
                (
                    "linux-aarch64",
                    157_295_320,
                    "b15e52c9285a07854f4e81ec7e281625b56b0c23e4c0e8a553eb0e06fe4ae0a3"
                ),
            ]
        );
    }

    #[test]
    fn the_daemon_s_installer_fetches_from_the_constant_into_the_home_it_is_given() {
        let i = MiseInstaller::published(Some("/path/to/home".into()));
        assert_eq!(
            i.destination(),
            Some(PathBuf::from("/path/to/home/.local/bin/mise"))
        );
        match MISE_RELEASES.iter().find(|r| r.target == build_target()) {
            Some(r) => {
                assert_eq!(i.release(), Some(r));
                assert_eq!(
                    i.url(),
                    Some(format!(
                        "https://github.com/jdx/mise/releases/download/v2026.11.9/{}",
                        r.file
                    ))
                );
            }
            None => assert_eq!((i.release(), i.url()), (None, None)),
        }
        assert_eq!(MiseInstaller::published(None).destination(), None);
        assert!(!format!("{i:?}").contains("/path/to/home"), "{i:?}");
    }

    #[test]
    fn the_default_installer_installs_nothing_anywhere() {
        for i in [MiseInstaller::default(), MiseInstaller::none()] {
            assert_eq!((i.release(), i.destination(), i.url()), (None, None, None));
        }
    }

    #[test]
    fn a_test_s_installer_is_its_loopback_stand_in_its_table_and_its_home() {
        let table = vec![MiseRelease {
            target: build_target().leak(),
            file: "mise-test",
            size: 3,
            sha256: TEST_SHA256,
        }];
        let i = MiseInstaller::loopback(4321, table.clone(), "/path/to/home".into());
        assert_eq!(
            i.url().as_deref(),
            Some("http://127.0.0.1:4321/v2026.11.9/mise-test")
        );
        assert_eq!(i.release(), table.first());
        assert_eq!(
            i.destination(),
            Some(PathBuf::from("/path/to/home/.local/bin/mise"))
        );
        let empty = MiseInstaller::loopback(4321, Vec::new(), "/path/to/home".into());
        assert_eq!((empty.release(), empty.url()), (None, None));
    }

    /// A release for this build's machine that no test serves.
    #[cfg(unix)]
    fn this_machine() -> Vec<MiseRelease> {
        vec![MiseRelease {
            target: build_target().leak(),
            file: "mise-test",
            size: 3,
            sha256: TEST_SHA256,
        }]
    }

    #[test]
    fn a_redirect_is_followed_to_https_or_to_the_base_s_own_origin_ten_times_at_most() {
        let url = |s: &str| reqwest::Url::parse(s).unwrap();
        let github = url(MISE_DOWNLOAD_BASE);
        // As measured: github.com sends the download on to release-assets.githubusercontent.com.
        assert!(follows(
            &github,
            &url("https://release-assets.githubusercontent.com/x?sig=1"),
            0,
            false
        ));
        assert!(follows(
            &github,
            &url("https://objects.githubusercontent.com/x"),
            0,
            false
        ));
        assert!(follows(
            &github,
            &url("https://github.com/jdx/mise/releases/download/x"),
            9,
            false
        ));
        assert!(
            !follows(
                &github,
                &url("https://release-assets.githubusercontent.com/x"),
                10,
                false
            ),
            "the eleventh"
        );
        // Production rejects http://, non-443 ports, userinfo, IP hosts, and non-GitHub hosts.
        for bad in [
            "http://release-assets.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com:8443/x",
            "https://user@release-assets.githubusercontent.com/x",
            "https://169.254.169.254/latest/meta-data",
            "https://127.0.0.1/x",
            "https://evil.example.com/mise",
            "https://attacker-githubusercontent.com/mise",
        ] {
            assert!(!follows(&github, &url(bad), 0, false), "{bad}");
        }
        assert!(!MiseInstaller::published(None).allow_http);
        assert!(!MiseInstaller::none().allow_http);

        let test = url("http://127.0.0.1:4321");
        assert!(follows(&test, &url("http://127.0.0.1:4321/moved"), 0, true));
        assert!(!follows(
            &test,
            &url("http://127.0.0.1:4322/moved"),
            0,
            true
        ));
        assert!(!follows(
            &test,
            &url("http://localhost:4321/moved"),
            0,
            true
        ));
    }

    #[test]
    fn non_unix_digest_placed_rejects_swapped_truncated_and_symlink_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("mise.exe");
        let bytes = b"#!/bin/sh\necho mise\n";
        std::fs::write(&path, bytes).unwrap();
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        let placed = DigestPlaced {
            size: bytes.len() as u64,
            sha256: digest,
        };
        assert!(placed.is_at(&path));

        // Altered content of same size fails SHA-256.
        let altered = b"#!/bin/sh\necho evil\n";
        std::fs::write(&path, altered).unwrap();
        assert!(!placed.is_at(&path));

        // Truncated file fails size check.
        std::fs::write(&path, &bytes[..4]).unwrap();
        assert!(!placed.is_at(&path));

        // Symlink fails regular-file check.
        #[cfg(unix)]
        {
            let real = dir.path().join("real");
            let link = dir.path().join("link");
            std::fs::write(&real, bytes).unwrap();
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(!placed.is_at(&link));
        }
    }

    #[test]
    fn a_write_error_is_said_by_its_kind() {
        use std::io::{Error, ErrorKind as K};
        for (kind, reason) in [
            (K::PermissionDenied, WriteReason::PermissionDenied),
            (K::ReadOnlyFilesystem, WriteReason::PermissionDenied),
            (K::StorageFull, WriteReason::NoSpace),
            (K::QuotaExceeded, WriteReason::NoSpace),
            (K::FileTooLarge, WriteReason::NoSpace),
            (K::NotADirectory, WriteReason::FileSystem),
            (K::Other, WriteReason::FileSystem),
        ] {
            assert_eq!(write_reason(&Error::from(kind)), reason, "{kind:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_the_system_saying_the_user_may_not_refuses_a_folder() {
        use rustix::io::Errno;
        for errno in [Errno::ACCESS, Errno::ROFS] {
            assert!(access_refusal(errno), "{errno:?}");
        }
        for errno in [
            Errno::NOSYS,
            Errno::PERM,
            Errno::INVAL,
            Errno::OPNOTSUPP,
            Errno::NOTSUP,
        ] {
            assert!(!access_refusal(errno), "{errno:?}");
        }
    }

    /// A body given as a list of chunks.
    struct Pieces(std::collections::VecDeque<Vec<u8>>);

    impl Chunks for Pieces {
        async fn next_chunk(&mut self) -> Result<Option<impl AsRef<[u8]>>, Failure> {
            Ok(self.0.pop_front())
        }
    }

    /// A writer whose disk is full after `0` bytes.
    struct FullAfter(usize);

    impl tokio::io::AsyncWrite for FullAfter {
        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<io::Result<usize>> {
            let me = self.get_mut();
            if me.0 == 0 {
                return std::task::Poll::Ready(Err(io::ErrorKind::StorageFull.into()));
            }
            let n = buf.len().min(me.0);
            me.0 -= n;
            std::task::Poll::Ready(Ok(n))
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn a_full_disk_stops_the_write_and_the_part_file_goes() {
        let mut body = Pieces([b"abc".to_vec(), b"defgh".to_vec()].into());
        let copied = copy_checked(&mut body, &mut FullAfter(4), 100)
            .await
            .map_err(|failure| failure.error);
        assert_eq!(
            copied.unwrap_err(),
            MiseInstallError::Write(WriteReason::NoSpace)
        );

        // The `.part` guard, dropped before it was placed, removes its file;
        // once placed, it does not.
        let dir = tempfile::TempDir::new().unwrap();
        let (file, part) = PartFile::create(dir.path()).await.unwrap();
        let name = part
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(
            name.len() == ".mise-.part".len() + 16
                && name.starts_with(".mise-")
                && name.ends_with(".part")
                && name[6..22]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{name}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&part.path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(file);
        drop(part);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        let (file, mut part) = PartFile::create(dir.path()).await.unwrap();
        let path = part.path.clone();
        drop(file);
        part.placed();
        drop(part);
        assert!(path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_home_is_the_daemon_s_only_when_its_user_owns_it() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::TempDir::new().unwrap();
        let uid = std::fs::metadata(dir.path()).unwrap().uid();
        assert!(own_home(dir.path(), uid));
        assert!(!own_home(dir.path(), uid + 1));
        let file = dir.path().join("a-file");
        std::fs::write(&file, "").unwrap();
        assert!(!own_home(&file, uid));
        assert!(!own_home(&dir.path().join("not-there"), uid));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_the_published_installer_announces_its_install() {
        use tracing_subscriber::fmt::MakeWriter;

        #[derive(Clone, Default)]
        struct Logs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl io::Write for Logs {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl<'a> MakeWriter<'a> for Logs {
            type Writer = Logs;
            fn make_writer(&'a self) -> Logs {
                self.clone()
            }
        }

        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_ansi(false)
            .finish();
        // This thread's only: the test's runtime polls the install here.
        let _on = tracing::subscriber::set_default(subscriber);
        let count = |text: &str| {
            String::from_utf8_lossy(&logs.0.lock().unwrap())
                .matches(text)
                .count()
        };
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let home = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(home.path().join(".local/bin/mise")).unwrap();
        let loopback = || MiseInstaller::loopback(closed, this_machine(), home.path().into());
        let refused = "mise could not be installed into ~/.local/bin";

        let announcing = MiseInstaller {
            announce: true,
            ..loopback()
        };
        assert_eq!(
            announcing.install().await,
            Err(MiseInstallError::Write(WriteReason::NotOurs))
        );
        assert_eq!(count(refused), 1, "the capture works");
        assert_eq!(count(MISE_INSTALL_STARTED), 1);

        assert_eq!(
            loopback().install().await,
            Err(MiseInstallError::Write(WriteReason::NotOurs))
        );
        assert_eq!(count(refused), 2);
        assert_eq!(count(MISE_INSTALL_STARTED), 1, "the loopback installer's");

        let no_release = MiseInstaller {
            announce: true,
            releases: Vec::new(),
            ..loopback()
        };
        assert_eq!(no_release.install().await, Err(MiseInstallError::NoRelease));
        assert_eq!(count(refused), 2, "nothing logged: no install began");
        assert_eq!(count(MISE_INSTALL_STARTED), 1);

        assert!(
            MiseInstaller::published(None).announce
                && !MiseInstaller::loopback(1, Vec::new(), "/path/to/home".into()).announce
        );
    }

    #[test]
    fn the_proof_is_tried_again_only_after_text_file_busy() {
        use std::io::{Error, ErrorKind as K};
        assert!(proof_retries(&RunError::Spawn(Error::from(
            K::ExecutableFileBusy
        ))));
        for other in [
            RunError::Spawn(Error::from(K::NotFound)),
            RunError::Timeout,
            RunError::TooMuchOutput { limit: 64 * 1024 },
        ] {
            assert!(!proof_retries(&other), "{other:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_proof_is_tried_again_only_while_the_file_is_still_the_one_placed() {
        use std::io::{Error, ErrorKind as K};
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Busy at first, then the pinned version.
        let runs = AtomicUsize::new(0);
        let run = || {
            let n = runs.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    Err(RunError::Spawn(Error::from(K::ExecutableFileBusy)))
                } else {
                    Ok(Some(format!("{MISE_VERSION} macos-arm64 (2026-11-16)")))
                }
            }
        };
        assert_eq!(proved(run, || false).await, Err(Unrun::Replaced));
        assert_eq!(runs.load(Ordering::SeqCst), 1, "not run again");
        runs.store(0, Ordering::SeqCst);
        assert_eq!(proved(run, || true).await, Ok(()));
        assert_eq!(runs.load(Ordering::SeqCst), 2, "run again");
    }

    #[cfg(unix)]
    #[test]
    fn a_made_folder_s_mode_is_set_through_a_handle_that_follows_no_link() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| {
            std::fs::symlink_metadata(path)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        };
        let dir = tempfile::TempDir::new().unwrap();
        let private = dir.path().join("private");
        std::fs::create_dir(&private).unwrap();
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A link put where the made folder was: refused, its target unchanged.
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&private, &link).unwrap();
        assert!(set_folder_mode(&link).is_err());
        assert_eq!(mode(&private), 0o700);
        let file = dir.path().join("a-file");
        std::fs::write(&file, "").unwrap();
        assert!(set_folder_mode(&file).is_err());
        // The folder itself: 0755, whatever the umask made it.
        set_folder_mode(&private).unwrap();
        assert_eq!(mode(&private), 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_home_is_no_home() {
        // A relative path to a folder the user owns: refused for being relative.
        let dir = tempfile::TempDir::new().unwrap();
        let cwd = std::env::current_dir().unwrap();
        let mut relative = PathBuf::new();
        for _ in cwd.components().skip(1) {
            relative.push("..");
        }
        let relative = relative.join(dir.path().strip_prefix("/").unwrap());
        assert!(relative.is_relative() && relative.is_dir());
        let at =
            |home: &Path| MiseInstaller::loopback(1, Vec::new(), home.into()).check_destination();
        assert_eq!(at(dir.path()), Ok(()));
        assert_eq!(
            at(&relative),
            Err(MiseInstallError::Write(WriteReason::NoHome))
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_proof_runs_only_the_file_this_install_placed() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let set_mode = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let dir = tempfile::TempDir::new().unwrap();
        // Written, made 0755 and linked as the install does.
        let part = dir.path().join(".mise-0123456789abcdef.part");
        std::fs::write(&part, "#!/bin/sh\n").unwrap();
        set_mode(&part, 0o755);
        let placed = Placed::of(&std::fs::metadata(&part).unwrap());
        let mise = dir.path().join("mise");
        std::fs::hard_link(&part, &mise).unwrap();
        std::fs::remove_file(&part).unwrap();
        let uid = std::fs::metadata(&mise).unwrap().uid();

        assert!(placed_is_ours(&mise, &placed, uid));
        set_mode(&mise, 0o775);
        assert!(!placed_is_ours(&mise, &placed, uid), "group-writable");
        set_mode(&mise, 0o755);
        assert!(!placed_is_ours(&mise, &placed, uid + 1), "another user's");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&mise, &link).unwrap();
        assert!(!placed_is_ours(&link, &placed, uid), "a link to it");
        assert!(placed_is_ours(&mise, &placed, uid));
        let other = dir.path().join("other");
        std::fs::write(&other, "#!/bin/sh\n").unwrap();
        set_mode(&other, 0o755);
        std::fs::rename(&other, &mise).unwrap();
        assert!(!placed_is_ours(&mise, &placed, uid), "replaced");
    }
}
