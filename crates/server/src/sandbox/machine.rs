//! What this runtime is, for the sandbox tools that run on some machines
//! only. It reads two files and opens one device; it runs no program.

use std::fs::OpenOptions;

use smithagents_core::sandbox::SandboxKind;

/// The file macOS keeps its version in.
const MAC_PLIST: &str = "/System/Library/CoreServices/SystemVersion.plist";
/// The file Linux keeps its distribution in.
const OS_RELEASE: &str = "/etc/os-release";
/// The device KVM is used through.
const KVM_DEVICE: &str = "/dev/kvm";

/// The machine a daemon runs on, as far as the sandbox tools care.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Machine {
    /// A Mac; `version` is macOS's, when it could be read.
    Mac {
        apple_silicon: bool,
        version: Option<(u32, u32)>,
    },
    /// A Linux; `name` is the distribution's first word, `id` its `ID`.
    Linux {
        name: Option<String>,
        id: Option<String>,
        version: Option<(u32, u32)>,
        kvm: bool,
    },
    /// Neither.
    Other,
}

/// `"14.6"` as `(14, 6)`, `"12"` as `(12, 0)`; `None` for anything else.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = match parts.next() {
        Some(minor) => minor.parse().ok()?,
        None => 0,
    };
    Some((major, minor))
}

/// The value of `ProductVersion` in a macOS version plist.
fn plist_version(plist: &str) -> Option<(u32, u32)> {
    let after = plist.split("<key>ProductVersion</key>").nth(1)?;
    let value = after.split("<string>").nth(1)?.split("</string>").next()?;
    parse_version(value)
}

/// The value of `key` in an `os-release` file, without its quotes.
fn release_value(release: &str, key: &str) -> Option<String> {
    release.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches(['"', '\'']).to_owned())
    })
}

impl Machine {
    /// This runtime: the build's target, `/System/Library/CoreServices/SystemVersion.plist`'s
    /// `ProductVersion` on macOS, `/etc/os-release`'s `NAME`, `ID` and `VERSION_ID` on Linux,
    /// and whether `/dev/kvm` opens for reading and writing.
    pub fn here() -> Machine {
        let os = std::env::consts::OS;
        let plist = (os == "macos")
            .then(|| std::fs::read_to_string(MAC_PLIST).ok())
            .flatten();
        let release = (os == "linux")
            .then(|| std::fs::read_to_string(OS_RELEASE).ok())
            .flatten();
        let kvm = os == "linux"
            && OpenOptions::new()
                .read(true)
                .write(true)
                .open(KVM_DEVICE)
                .is_ok();
        Machine::read(
            os,
            std::env::consts::ARCH,
            plist.as_deref(),
            release.as_deref(),
            kvm,
        )
    }

    /// The same from given inputs, for tests.
    pub fn read(
        os: &str,
        arch: &str,
        mac_plist: Option<&str>,
        os_release: Option<&str>,
        kvm: bool,
    ) -> Machine {
        match os {
            "macos" => Machine::Mac {
                apple_silicon: arch == "aarch64",
                version: mac_plist.and_then(plist_version),
            },
            "linux" => {
                let release = os_release.unwrap_or_default();
                let name = release_value(release, "NAME")
                    .and_then(|name| name.split_whitespace().next().map(str::to_owned));
                Machine::Linux {
                    name,
                    id: release_value(release, "ID"),
                    version: release_value(release, "VERSION_ID")
                        .as_deref()
                        .and_then(parse_version),
                    kvm,
                }
            }
            _ => Machine::Other,
        }
    }

    /// MACHINE: "macOS 14.6 on Apple silicon", "an Intel Mac", "Debian 12", "Ubuntu 24.04 without KVM", "Linux".
    pub fn said(&self, kind: SandboxKind) -> String {
        match self {
            Machine::Mac {
                apple_silicon: false,
                ..
            } => "an Intel Mac".to_owned(),
            Machine::Mac {
                version: Some((major, minor)),
                ..
            } => format!("macOS {major}.{minor} on Apple silicon"),
            Machine::Mac { version: None, .. } => "macOS on Apple silicon".to_owned(),
            Machine::Linux { name: None, .. } => "Linux".to_owned(),
            Machine::Linux {
                name: Some(name),
                id,
                version,
                kvm,
            } => {
                let mut said = name.clone();
                if let Some((major, minor)) = version {
                    said.push(' ');
                    said.push_str(&major.to_string());
                    if *minor != 0 {
                        // Ubuntu's are always year.month ("24.04"); another's is as it is.
                        if id.as_deref() == Some("ubuntu") {
                            said.push_str(&format!(".{minor:02}"));
                        } else {
                            said.push_str(&format!(".{minor}"));
                        }
                    }
                }
                if kind == SandboxKind::DockerSandboxes && !kvm && self.is_ubuntu_24_04_or_later() {
                    said.push_str(" without KVM");
                }
                said
            }
            Machine::Other => "a system that is neither macOS nor Linux".to_owned(),
        }
    }

    /// Whether `kind` runs here: Strands Box on Apple silicon with macOS 15 or later, or any Linux; Docker
    /// Sandboxes on Apple silicon with macOS 14 or later, or Ubuntu 24.04 or later with KVM. A macOS version
    /// that could not be read is not refused (the tool's own check says).
    pub fn runs(&self, kind: SandboxKind) -> bool {
        match (self, kind) {
            (
                Machine::Mac {
                    apple_silicon,
                    version,
                },
                _,
            ) => {
                let minimum = match kind {
                    SandboxKind::StrandsBox => (15, 0),
                    SandboxKind::DockerSandboxes => (14, 0),
                };
                *apple_silicon && version.is_none_or(|version| version >= minimum)
            }
            (Machine::Linux { .. }, SandboxKind::StrandsBox) => true,
            (Machine::Linux { kvm, .. }, SandboxKind::DockerSandboxes) => {
                *kvm && self.is_ubuntu_24_04_or_later()
            }
            (Machine::Other, _) => false,
        }
    }

    fn is_ubuntu_24_04_or_later(&self) -> bool {
        matches!(
            self,
            Machine::Linux { id: Some(id), version: Some(version), .. }
                if id == "ubuntu" && *version >= (24, 4)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithagents_core::sandbox::SandboxKind;

    const PLIST_14_6: &str = "<dict>\n\t<key>ProductName</key>\n\t<string>macOS</string>\n\t<key>ProductVersion</key>\n\t<string>14.6</string>\n</dict>";
    const PLIST_15_1: &str = "<dict>\n\t<key>ProductName</key>\n\t<string>macOS</string>\n\t<key>ProductVersion</key>\n\t<string>15.1</string>\n</dict>";
    const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";
    const UBUNTU_22_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"22.04\"\nID=ubuntu\n";
    const DEBIAN_12: &str = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"12\"\nID=debian\n";

    #[test]
    fn the_machine_as_its_inputs_say() {
        use SandboxKind::{DockerSandboxes as Ds, StrandsBox as Sb};
        let mac = |arch, plist| Machine::read("macos", arch, plist, None, false);
        let linux = |release, kvm| Machine::read("linux", "x86_64", None, Some(release), kvm);
        let m = mac("aarch64", Some(PLIST_14_6));
        assert_eq!(m.said(Sb), "macOS 14.6 on Apple silicon");
        assert!(!m.runs(Sb) && m.runs(Ds));
        assert!(mac("aarch64", Some(PLIST_15_1)).runs(Sb));
        let intel = mac("x86_64", Some(PLIST_15_1));
        assert_eq!(intel.said(Sb), "an Intel Mac");
        assert!(!intel.runs(Sb) && !intel.runs(Ds));
        assert!(
            mac("aarch64", None).runs(Sb),
            "an unread version is not refused"
        );
        assert!(linux(UBUNTU_24_04, true).runs(Ds) && linux(UBUNTU_24_04, true).runs(Sb));
        assert!(!linux(UBUNTU_24_04, false).runs(Ds));
        assert_eq!(
            linux(UBUNTU_24_04, false).said(Ds),
            "Ubuntu 24.04 without KVM"
        );
        assert!(!linux(UBUNTU_22_04, true).runs(Ds));
        assert_eq!(linux(DEBIAN_12, true).said(Ds), "Debian 12");
        assert!(!linux(DEBIAN_12, true).runs(Ds) && linux(DEBIAN_12, false).runs(Sb));
        assert_eq!(linux("", false).said(Sb), "Linux");
        assert_eq!(
            Machine::read("windows", "x86_64", None, None, false),
            Machine::Other
        );
    }

    #[test]
    fn a_machine_that_is_neither_says_its_system() {
        let other = Machine::read("windows", "x86_64", None, None, false);
        assert_eq!(
            other.said(SandboxKind::StrandsBox),
            "a system that is neither macOS nor Linux"
        );
        assert!(!other.runs(SandboxKind::StrandsBox) && !other.runs(SandboxKind::DockerSandboxes));
    }

    #[test]
    fn a_one_digit_minor_is_not_padded_unless_the_system_is_ubuntu() {
        let linux = |release| Machine::read("linux", "x86_64", None, Some(release), true);
        let rhel_9_4 = "NAME=\"Red Hat Enterprise Linux\"\nVERSION_ID=\"9.4\"\nID=rhel\n";
        let other_3_9 = "NAME=\"Example\"\nVERSION_ID=\"3.9\"\nID=example\n";
        assert_eq!(
            linux(rhel_9_4).said(SandboxKind::StrandsBox),
            "Red 9.4",
            "the first word of the name, then the version as it is"
        );
        assert_eq!(
            linux(other_3_9).said(SandboxKind::StrandsBox),
            "Example 3.9"
        );
        assert_eq!(
            linux(UBUNTU_24_04).said(SandboxKind::StrandsBox),
            "Ubuntu 24.04"
        );
        assert_eq!(
            linux("NAME=\"Ubuntu\"\nVERSION_ID=\"20.10\"\nID=ubuntu\n")
                .said(SandboxKind::StrandsBox),
            "Ubuntu 20.10"
        );
    }

    #[test]
    fn here_reads_files_and_runs_nothing() {
        // Whatever this machine is, it names itself and says its own answer.
        let here = Machine::here();
        assert!(!here.said(SandboxKind::StrandsBox).is_empty());
        // Its variant is the build's own system.
        match std::env::consts::OS {
            "macos" => assert!(matches!(here, Machine::Mac { .. }), "{here:?}"),
            "linux" => assert!(matches!(here, Machine::Linux { .. }), "{here:?}"),
            _ => assert_eq!(here, Machine::Other),
        }
    }
}
