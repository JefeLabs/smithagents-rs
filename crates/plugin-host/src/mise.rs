//! The pinned mise and the shape of the installer that places it.
//!
//! mise is what installs a plugin's commands. When an install finds none, the
//! daemon installs this one release, whose size and SHA-256 are written here
//! and reviewed: nothing is fetched at run time to decide what is trusted.
//! This module only knows where mise would come from and where it would go;
//! it downloads nothing and writes nothing.

use std::fmt;
use std::path::PathBuf;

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
        }
    }

    /// The table's release for this build's machine ([`build_target`]).
    pub fn release(&self) -> Option<&MiseRelease> {
        let target = build_target();
        self.releases.iter().find(|r| r.target == target)
    }

    /// `<home>/.local/bin/mise`; `None` without a home.
    pub fn destination(&self) -> Option<PathBuf> {
        self.home
            .as_ref()
            .map(|home| home.join(".local").join("bin").join("mise"))
    }

    /// `<base>/v<MISE_VERSION>/<file>` of this machine's release.
    pub fn url(&self) -> Option<String> {
        let base = self.base.as_ref()?;
        let release = self.release()?;
        Some(format!("{base}/v{MISE_VERSION}/{}", release.file))
    }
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
            MiseInstaller::loopback(4321, Vec::new(), "/path/to/home".into()).release(),
            None
        );
    }
}
