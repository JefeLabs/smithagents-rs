//! The environment every `sbx` call is given: a short allowlist of the
//! daemon's own variables, sbx's telemetry switch, and, for a turn's `exec`
//! only, the values of the turn's plain routes.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::back::{CLEAN_AGAIN_AFTER, CLEAN_AGAIN_FOR, STOPPING_STOP_FOR};
use super::close::UNDELIVERED_FOR;
use crate::limits::MachineProbe;
use crate::paths::Paths;
use crate::sandbox::routes::{sbx_sets_itself, SBX_ENV_ALLOWLIST, SBX_LINUX_ENV};
use crate::service::AFTER_TURN_WHEN_STOPPING;

/// Set on every sbx call, after the daemon's own variables (the binding's
/// `fixed_env` says the same).
pub const SBX_TELEMETRY_OFF: (&str, &str) = ("SBX_NO_TELEMETRY", "1");

/// How long a Docker Sandboxes step outside a making waits for its
/// repository's lock.
pub const REPO_WAIT_FOR: Duration = Duration::from_secs(60);

/// How much shorter the adapter's bound for the after-steps of a daemon that
/// is stopping is than the service's own ([`AFTER_TURN_WHEN_STOPPING`]): the
/// service's bound starts before the after-steps read the file, so the
/// adapter ends its last stop first.
pub const STOPPING_MARGIN: Duration = Duration::from_millis(200);

/// The system the daemon runs on, as far as Docker Sandboxes' address is
/// concerned: SmithAgents knows where sbx keeps its socket on macOS only.
/// Given, not read at each use, so a test can name either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    MacOs,
    Other,
}

impl System {
    /// The system this daemon was built for.
    #[must_use]
    pub fn here() -> System {
        if cfg!(target_os = "macos") {
            System::MacOs
        } else {
            System::Other
        }
    }
}

/// What the adapter is made from. No `Debug`: the environment holds values.
/// Made only by [`SbxConfig::new`], which gives every wait and bound its
/// production value (a test then sets the fields it times): a struct literal
/// outside this crate does not compile.
#[non_exhaustive]
pub struct SbxConfig {
    /// The system, which says whether sbx's address is known (the way back).
    pub system: System,
    /// The daemon's home: the adapter's files are under it.
    pub paths: Paths,
    /// sbx's environment, read once when the daemon starts.
    pub env: SbxEnv,
    /// Where `--memory` is read at each `create`.
    pub probe: Arc<dyn MachineProbe>,
    /// `std::thread::available_parallelism()`, read once by the daemon; `None`
    /// when it gave no reading.
    pub cpus: Option<usize>,
    /// How long a step outside a making waits for a repository's lock.
    pub repo_wait: Duration,
    /// All the after-steps have while the daemon stops: the service's
    /// `AFTER_TURN_WHEN_STOPPING` less `STOPPING_MARGIN` (1.8 s) in
    /// production. Tests give more.
    pub stopping_for: Duration,
    /// What `stopping_for` leaves for the stop after the removals:
    /// `back::STOPPING_STOP_FOR` (1 s) in production.
    pub stopping_stop_for: Duration,
    /// All the close's question has, the waits for a repository's lock
    /// included: `close::UNDELIVERED_FOR` (20 s) in production. Tests give
    /// less where they time it.
    pub undelivered_for: Duration,
    /// How long after a turn whose clearing up was refused it is tried again:
    /// `back::CLEAN_AGAIN_AFTER` (15 s) in production.
    pub clean_again_after: Duration,
    /// All the clearing up again has, the waits for a repository's lock
    /// included: `back::CLEAN_AGAIN_FOR` (45 s) in production.
    pub clean_again_for: Duration,
}

impl SbxConfig {
    /// The adapter's configuration as the daemon runs it: this system, the
    /// production waits and bounds ([`REPO_WAIT_FOR`], the service's
    /// `AFTER_TURN_WHEN_STOPPING` less `STOPPING_MARGIN` and
    /// `STOPPING_STOP_FOR` for the stopping path, `UNDELIVERED_FOR` for the
    /// close's question), over the daemon's
    /// home, sbx's environment, the machine's probe and CPU count.
    #[must_use]
    pub fn new(
        paths: Paths,
        env: SbxEnv,
        probe: Arc<dyn MachineProbe>,
        cpus: Option<usize>,
    ) -> SbxConfig {
        SbxConfig {
            system: System::here(),
            paths,
            env,
            probe,
            cpus,
            repo_wait: REPO_WAIT_FOR,
            stopping_for: AFTER_TURN_WHEN_STOPPING.saturating_sub(STOPPING_MARGIN),
            stopping_stop_for: STOPPING_STOP_FOR,
            undelivered_for: UNDELIVERED_FOR,
            clean_again_after: CLEAN_AGAIN_AFTER,
            clean_again_for: CLEAN_AGAIN_FOR,
        }
    }
}

/// The daemon's variables that sbx is given, read once. No `Debug`: it holds
/// the daemon's variables.
pub struct SbxEnv {
    vars: Vec<(OsString, OsString)>,
}

impl SbxEnv {
    /// The daemon's own environment, read now.
    #[must_use]
    pub fn from_daemon() -> SbxEnv {
        SbxEnv::from_snapshot(std::env::vars_os(), cfg!(target_os = "linux"))
    }

    /// Whether [`SbxEnv::from_snapshot`] reads a variable of this name: the
    /// allowlist's names and the three more that Linux has. The daemon keeps
    /// no other variable of its environment in the adapter, so the rest (its
    /// `SSH_AUTH_SOCK`, its `DOCKER_*`) is never held at all.
    #[must_use]
    pub fn reads(name: &OsStr) -> bool {
        SBX_ENV_ALLOWLIST
            .iter()
            .chain(&SBX_LINUX_ENV)
            .any(|own| name.as_encoded_bytes() == own.as_bytes())
    }

    /// The pairs of `vars` whose name sbx is given: the allowlist's, and on
    /// Linux the three more, each once (a name that comes twice keeps its last
    /// value), in the lists' order.
    #[must_use]
    pub fn from_snapshot<I: IntoIterator<Item = (OsString, OsString)>>(
        vars: I,
        linux: bool,
    ) -> SbxEnv {
        let snapshot: Vec<(OsString, OsString)> = vars.into_iter().collect();
        let linux_names: &[&str] = if linux { &SBX_LINUX_ENV } else { &[] };
        let vars = SBX_ENV_ALLOWLIST
            .iter()
            .chain(linux_names)
            .filter_map(|known| {
                snapshot
                    .iter()
                    .rev()
                    .find(|(name, _)| name.as_encoded_bytes() == known.as_bytes())
            })
            .cloned()
            .collect();
        SbxEnv { vars }
    }

    /// What a call is given: sbx's own pairs, then the telemetry switch, then
    /// each of `plain` whose name sbx does not set itself. Never
    /// `SSH_AUTH_SOCK`, and no `DOCKER_*` or `SBX_*` name of the daemon's.
    #[must_use]
    pub fn call_env(&self, plain: &[(String, OsString)]) -> Vec<(OsString, OsString)> {
        let mut env = self.vars.clone();
        env.push((
            OsString::from(SBX_TELEMETRY_OFF.0),
            OsString::from(SBX_TELEMETRY_OFF.1),
        ));
        env.extend(
            plain
                .iter()
                .filter(|(name, _)| !sbx_sets_itself(name))
                .map(|(name, value)| (OsString::from(name), value.clone())),
        );
        env
    }

    /// The person's home, where sbx keeps its own state.
    #[must_use]
    pub fn user_home(&self) -> Option<&Path> {
        self.vars
            .iter()
            .find(|(name, _)| name == "HOME")
            .map(|(_, value)| Path::new(value))
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::*;
    use crate::limits::ScriptedProbe;

    #[test]
    fn the_production_config_holds_the_production_bounds() {
        let paths = Paths {
            home: "/path/to/home".into(),
        };
        let probe = Arc::new(ScriptedProbe::plenty());
        let config = SbxConfig::new(paths, SbxEnv::from_snapshot([], false), probe, Some(4));
        assert_eq!(config.system, System::here());
        assert_eq!(config.cpus, Some(4));
        assert_eq!(config.repo_wait, REPO_WAIT_FOR);
        assert_eq!(config.repo_wait, Duration::from_secs(60));
        // Shorter than the service's bound, which starts before the
        // after-steps read the file: the last stop is the adapter's to end,
        // never the service's to cut.
        assert_eq!(
            config.stopping_for,
            AFTER_TURN_WHEN_STOPPING - STOPPING_MARGIN
        );
        assert_eq!(config.stopping_for, Duration::from_millis(1800));
        assert_eq!(STOPPING_MARGIN, Duration::from_millis(200));
        assert_eq!(config.stopping_stop_for, STOPPING_STOP_FOR);
        assert_eq!(config.stopping_stop_for, Duration::from_secs(1));
        assert_eq!(config.undelivered_for, UNDELIVERED_FOR);
        assert_eq!(config.undelivered_for, Duration::from_secs(20));
        assert_eq!(config.clean_again_after, CLEAN_AGAIN_AFTER);
        assert_eq!(config.clean_again_after, Duration::from_secs(15));
        assert_eq!(config.clean_again_for, CLEAN_AGAIN_FOR);
        assert_eq!(config.clean_again_for, Duration::from_secs(45));
        // The stop has a share inside the whole, so the removals before it
        // are not skipped.
        assert!(config.stopping_stop_for < config.stopping_for);
    }

    #[test]
    fn the_daemon_keeps_of_its_environment_only_the_names_sbx_reads() {
        for name in SBX_ENV_ALLOWLIST.iter().chain(&SBX_LINUX_ENV) {
            assert!(SbxEnv::reads(OsStr::new(name)), "{name}");
        }
        for name in [
            "SSH_AUTH_SOCK",
            "DOCKER_PASSWORD",
            "SBX_NO_TELEMETRY",
            "AWS_SECRET_ACCESS_KEY",
            "GIT_SSH_COMMAND",
            "path",
            "",
        ] {
            assert!(!SbxEnv::reads(OsStr::new(name)), "{name}");
        }
        // The snapshot the daemon takes: what `reads` lets through is what
        // `call_env` then holds, and nothing else is kept.
        let daemon = [
            ("PATH", "/usr/bin"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("DOCKER_PASSWORD", "5ecret-d0cker"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let kept = daemon.into_iter().filter(|(name, _)| SbxEnv::reads(name));
        let env = SbxEnv::from_snapshot(kept, true);
        let names: Vec<String> = env
            .call_env(&[])
            .into_iter()
            .map(|(n, _)| n.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["PATH", "XDG_RUNTIME_DIR", "SBX_NO_TELEMETRY"]);
    }

    #[test]
    fn sbx_is_given_its_allowlist_telemetry_off_and_a_turn_s_plain_routes_only() {
        let snapshot = [
            ("PATH", "/usr/bin"),
            ("HOME", "/path/to/home"),
            ("USER", "someone"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("DOCKER_PASSWORD", "5ecret-d0cker"),
            ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let mac = SbxEnv::from_snapshot(snapshot.clone(), false);
        let names = |env: Vec<(OsString, OsString)>| {
            env.into_iter()
                .map(|(n, _)| n.into_string().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(mac.call_env(&[])),
            ["PATH", "HOME", "USER", "SBX_NO_TELEMETRY"]
        );
        let linux = SbxEnv::from_snapshot(snapshot, true);
        assert_eq!(
            names(linux.call_env(&[])),
            [
                "PATH",
                "HOME",
                "USER",
                "XDG_RUNTIME_DIR",
                "SBX_NO_TELEMETRY"
            ]
        );
        let plain = [
            ("LOG_LEVEL".to_owned(), OsString::from("debug")),
            ("HOME".to_owned(), OsString::from("/elsewhere")),
        ];
        let with = linux.call_env(&plain);
        assert_eq!(
            names(with.clone()),
            [
                "PATH",
                "HOME",
                "USER",
                "XDG_RUNTIME_DIR",
                "SBX_NO_TELEMETRY",
                "LOG_LEVEL"
            ]
        );
        assert!(with
            .iter()
            .any(|(n, v)| n == "HOME" && v == "/path/to/home"));
        assert_eq!(linux.user_home(), Some(Path::new("/path/to/home")));
    }
}
