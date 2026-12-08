//! The environment every `box` call is given: a short allowlist of the
//! daemon's own variables, what the call itself is given, and box's own
//! names, set last so that they win.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::child_env::box_process_env;
use crate::sandbox::routes::{box_sets_itself, BOX_ENV_ALLOWLIST};

/// Set on every box call, whatever the binding says.
pub const BOX_TELEMETRY_OFF: [(&str, &str); 2] = [("BOX_TELEMETRY", "0"), ("DO_NOT_TRACK", "1")];

/// What the adapter is made from. `Clone`, and no `Debug`: it holds the
/// daemon's variables.
#[derive(Clone)]
pub struct BoxConfig {
    /// The daemon's home: box's home is `<home>/box`, its `HOME`
    /// `<home>/box/home`.
    pub home: PathBuf,
    /// The person's home: `~/…` in sentences, and cargo's default folders.
    pub user_home: Option<PathBuf>,
    /// The daemon's environment at its start.
    pub env: Vec<(OsString, OsString)>,
}

impl BoxConfig {
    /// Box's own home (`BOX_HOME`), in the daemon's.
    #[must_use]
    pub fn box_home(&self) -> PathBuf {
        self.home.join("box")
    }

    /// The `HOME` box is given: a folder of the daemon's own, never the
    /// person's.
    #[must_use]
    pub fn box_user_home(&self) -> PathBuf {
        self.box_home().join("home")
    }

    /// Whether [`BoxEnv`] reads the variable `name` from [`BoxConfig::env`]:
    /// the allowlist's names, `RUSTUP_HOME` and `CARGO_HOME`. The daemon keeps
    /// no other variable in the adapter.
    #[must_use]
    pub fn reads(name: &OsStr) -> bool {
        let known = |own: &str| name.as_encoded_bytes() == own.as_bytes();
        BOX_ENV_ALLOWLIST.iter().any(|own| known(own))
            || CARGO_HOME_NAMES.iter().any(|own| known(own))
    }
}

/// The names of cargo's two folders, which [`cargo_homes`] reads.
const CARGO_HOME_NAMES: [&str; 2] = ["RUSTUP_HOME", "CARGO_HOME"];

/// Box's environment, read once: the allowlist's pairs, and box's own names
/// (`HOME`, `BOX_HOME`, the two telemetry variables, `NO_COLOR=1`, cargo's
/// folders). No `Debug`: it holds the daemon's variables.
pub struct BoxEnv {
    allowed: Vec<(OsString, OsString)>,
    own: Vec<(OsString, OsString)>,
}

impl BoxEnv {
    /// Reads `config.env` once. `exists` says whether a folder of the
    /// person's home is there (cargo's default folders are given only then).
    #[must_use]
    pub fn new(config: &BoxConfig, exists: impl Fn(&Path) -> bool) -> BoxEnv {
        let text = |value: PathBuf| value.into_os_string();
        let mut own = vec![
            (OsString::from("HOME"), text(config.box_user_home())),
            (OsString::from("BOX_HOME"), text(config.box_home())),
        ];
        own.extend(
            BOX_TELEMETRY_OFF
                .iter()
                .map(|&(name, value)| (OsString::from(name), OsString::from(value))),
        );
        own.push((OsString::from("NO_COLOR"), OsString::from("1")));
        own.extend(cargo_homes(
            &config.env,
            config.user_home.as_deref(),
            exists,
        ));
        BoxEnv {
            allowed: box_process_env(&config.env),
            own,
        }
    }

    /// The allowlist's pairs, then `more` less every name
    /// [`box_sets_itself`] holds (a later name replaces an earlier one),
    /// then box's own names last, so they win: nothing given to box can move
    /// its home, turn its telemetry on or change its `PATH`.
    #[must_use]
    pub fn with(
        &self,
        more: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Vec<(OsString, OsString)> {
        let mut env: Vec<(OsString, OsString)> = Vec::new();
        let given = more
            .into_iter()
            .filter(|(name, _)| !name.to_str().is_some_and(box_sets_itself));
        for pair in self.allowed.iter().cloned().chain(given) {
            put(&mut env, pair);
        }
        for pair in self.own.iter().cloned() {
            put(&mut env, pair);
        }
        env
    }
}

/// Sets `pair` in `env`: a name that is there takes the new value in its
/// place, else the pair is added at the end.
fn put(env: &mut Vec<(OsString, OsString)>, pair: (OsString, OsString)) {
    match env.iter_mut().find(|(name, _)| *name == pair.0) {
        Some(slot) => slot.1 = pair.1,
        None => env.push(pair),
    }
}

/// `RUSTUP_HOME` and `CARGO_HOME`: the daemon's own values when set, else
/// `<user_home>/.rustup` and `<user_home>/.cargo` when that folder exists (a
/// grant on a missing path can be refused). Paths, not secrets.
#[must_use]
pub fn cargo_homes(
    env: &[(OsString, OsString)],
    user_home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Vec<(OsString, OsString)> {
    [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")]
        .into_iter()
        .filter_map(|(name, folder)| {
            let own = env.iter().rev().find(|(set, _)| set == name);
            if let Some((_, value)) = own {
                return Some((OsString::from(name), value.clone()));
            }
            let found = user_home?.join(folder);
            exists(&found).then(|| (OsString::from(name), found.into_os_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(p: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        p.iter()
            .map(|&(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    #[test]
    fn cargo_s_folders_are_the_daemon_s_else_the_person_s_that_exist() {
        let person = Path::new("/path/to/person");
        let own = pairs(&[("RUSTUP_HOME", "/path/to/rustup")]);
        let cargo = |p: &Path| p == Path::new("/path/to/person/.cargo");
        assert_eq!(
            cargo_homes(&own, Some(person), cargo),
            pairs(&[
                ("RUSTUP_HOME", "/path/to/rustup"),
                ("CARGO_HOME", "/path/to/person/.cargo")
            ])
        );
        assert_eq!(cargo_homes(&[], Some(person), |_| false), pairs(&[]));
        assert_eq!(cargo_homes(&[], None, |_| true), pairs(&[]));
    }

    #[test]
    fn the_config_reads_the_allowlist_and_cargo_s_two_folders_only() {
        for name in [
            "PATH",
            "USER",
            "LOGNAME",
            "TMPDIR",
            "LANG",
            "HOMEBREW_PREFIX",
            "RUSTUP_HOME",
            "CARGO_HOME",
        ] {
            assert!(BoxConfig::reads(OsStr::new(name)), "{name}");
        }
        for name in [
            "HOME",
            "SSH_AUTH_SOCK",
            "ANTHROPIC_API_KEY",
            "BOX_HOME",
            "DOCKER_HOST",
            "path",
            "",
        ] {
            assert!(!BoxConfig::reads(OsStr::new(name)), "{name}");
        }
        // The names the daemon keeps are the ones the environment reads.
        let env = pairs(&[
            ("PATH", "/usr/bin"),
            ("CARGO_HOME", "/path/to/cargo"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
        ]);
        let kept: Vec<_> = env
            .into_iter()
            .filter(|(name, _)| BoxConfig::reads(name))
            .collect();
        assert_eq!(
            kept,
            pairs(&[("PATH", "/usr/bin"), ("CARGO_HOME", "/path/to/cargo")])
        );
    }

    #[test]
    fn what_is_given_comes_after_the_allowlist_and_box_s_names_come_last() {
        let config = BoxConfig {
            home: PathBuf::from("/path/to/daemon"),
            user_home: Some(PathBuf::from("/path/to/person")),
            env: pairs(&[
                ("PATH", "/usr/bin"),
                ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ]),
        };
        let env = BoxEnv::new(&config, |_| false).with(pairs(&[
            ("TOKEN_FOR_A_ROUTE", "5ecret"),
            ("TOKEN_FOR_A_ROUTE", "5ecret-later"),
            ("BOX_TELEMETRY", "1"),
            ("HOME", "/path/to/elsewhere"),
        ]));
        assert_eq!(
            env,
            pairs(&[
                ("PATH", "/usr/bin"),
                ("TOKEN_FOR_A_ROUTE", "5ecret-later"),
                ("HOME", "/path/to/daemon/box/home"),
                ("BOX_HOME", "/path/to/daemon/box"),
                ("BOX_TELEMETRY", "0"),
                ("DO_NOT_TRACK", "1"),
                ("NO_COLOR", "1"),
            ])
        );
    }
}
