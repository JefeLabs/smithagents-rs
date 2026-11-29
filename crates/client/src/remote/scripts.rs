//! The two scripts the app runs on the daemon's machine, through
//! `sh -c '<script>' smithagents <arguments>` ([`super::Ssh::run`]).
//!
//! Each is one line of POSIX `sh`, a [`Script`] constant checked when it is
//! compiled: no single quote, no backslash, no line break (it travels in
//! single quotes, read first by the owner's login shell). A script is a
//! fixed text. What varies, the home and the listen address, reaches it only
//! as a positional argument, used only inside double quotes: never through
//! `eval`, never unquoted, never as a command's name. A line is printed with
//! `printf "key=%s" "$v"; echo`, so no value is ever read as a format.
//!
//! Both read the same in this machine's `/bin/sh` (bash in its POSIX mode)
//! and in a Linux `dash`: no `local`, `[[`, arrays, `echo -n`, `$'…'`,
//! `source` or `pipefail`. What a reader might take for a difference:
//! - `${h#??}` drops the `~/` a `case` pattern matched: `~` written in the
//!   word of `${h#~/}` would be expanded by the shell itself.
//! - `${l#*pid?:}` and `${p%%[!0-9]*}` (patterns in a parameter expansion,
//!   inside double quotes) take the digits after the lockfile's first
//!   `"pid":`, the key the daemon writes first.
//! - A line break for a `case` pattern is made as `$(printf x; echo; printf
//!   x)` with both `x` dropped: there is no `\n` to write.
//! - `sleep 0.2` is not POSIX: when that `sleep` refuses it, `sleep 1`
//!   stands for five of them, so the wait is 10 s either way.
//! - `wait <pid>` gives the exit code of a process that ended before it was
//!   asked: bash keeps it for its background jobs, dash for its jobs.
//! - `ps -p <pid> -o comm=` prints the path a process was started by on
//!   macOS and its name, cut to 15 characters, on Linux: a daemon is
//!   `smithagentsd` or ends in `/smithagentsd`.

use super::ssh::Script;

/// A script for a constant: a compile error when it cannot travel in single
/// quotes.
const fn checked(text: &'static str) -> Script {
    match Script::new(text) {
        Ok(script) => script,
        Err(_) => panic!("a script must be one line with no single quote and no backslash"),
    }
}

/// `h`: the daemon home, the first argument, `~/` at its start expanded
/// against `$HOME`.
macro_rules! home {
    () => {
        "h=\"$1\"; case \"$h\" in \"~/\"*) h=\"$HOME/${h#??}\";; esac; "
    };
}

/// `r=1`, and the lockfile's one line in `l`, when the lockfile in `h` names
/// a process that is alive (`kill -0`, which sends it nothing) and named
/// `smithagentsd`; else `r=0`. A pid another program has now is never taken
/// for the daemon.
macro_rules! running {
    () => {
        "r=0; l=; f=\"$h/run/daemon.json\"; \
         if [ -f \"$f\" ]; then l=\"$(cat \"$f\" 2>/dev/null)\"; \
         p=\"${l#*pid?:}\"; p=\"${p%%[!0-9]*}\"; \
         if [ -n \"$p\" ] && kill -0 \"$p\" 2>/dev/null; then \
         c=\"$(ps -p \"$p\" -o comm= 2>/dev/null)\"; \
         case \"$c\" in smithagentsd|*/smithagentsd) r=1;; esac; fi; fi; "
    };
}

/// The check: the home as the owner typed it (`$1`). It prints, after
/// whatever a login script printed, `smithagents_check=1`, then `os=` and
/// `arch=` (`uname -s`, `uname -m`), `user_home=`, `home=` (the daemon
/// home, expanded), `daemon=` (the one line `<home>/bin/smithagentsd
/// --version` printed; empty when there is none; `unusable` when it fails,
/// prints nothing or more than one line), `running=` (see `running!`) and,
/// with `running=1` only, `lock=` and the lockfile's line.
pub const CHECK_SCRIPT: Script = checked(concat!(
    home!(),
    "n=\"$(printf x; echo; printf x)\"; n=\"${n#x}\"; n=\"${n%x}\"; ",
    "echo smithagents_check=1; ",
    "printf \"os=%s\" \"$(uname -s)\"; echo; ",
    "printf \"arch=%s\" \"$(uname -m)\"; echo; ",
    "printf \"user_home=%s\" \"$HOME\"; echo; ",
    "printf \"home=%s\" \"$h\"; echo; ",
    "b=\"$h/bin/smithagentsd\"; v=; if [ -e \"$b\" ]; then ",
    "v=\"$(\"$b\" --version </dev/null 2>/dev/null)\" || v=unusable; ",
    "case \"$v\" in \"\"|*\"$n\"*) v=unusable;; esac; fi; ",
    "printf \"daemon=%s\" \"$v\"; echo; ",
    running!(),
    "echo \"running=$r\"; if [ \"$r\" = 1 ]; then printf \"lock=%s\" \"$l\"; echo; fi",
));

/// The start: the home as typed (`$1`) and the listen address (`$2`, empty
/// for none). It makes `<home>/run` (0700), moves `run/daemon.log` to
/// `daemon.log.1` when it is over 10 MiB, takes `PATH` from the marker line
/// it has the owner's login shell print (`"$SHELL" -lc`; nothing else that
/// shell prints is read, and its own `PATH` stays when that fails), and
/// runs `<home>/bin/smithagentsd --home <home> --no-idle-exit [--listen
/// <address>]` with `nohup`, in the background, with all three of its
/// descriptors away from the session (stdin from `/dev/null`, output
/// appended to `run/daemon.log`), so `ssh` returns while it runs.
///
/// It then waits up to 10 s for a lockfile that names a running daemon (see
/// `running!`) and prints `started=1` and `lock=` with its line. When the
/// daemon ends first with code 3, another holds the home: it waits for that
/// one's lockfile the same way. Any other end prints `started=0`,
/// `exit=<code>`, `log_begin=1` and the log's last 20 lines (of its last
/// 8 KiB); no lockfile in time prints the same with `exit=` empty. The
/// lockfile's line is printed on its standard output only, never into the
/// log.
pub const START_SCRIPT: Script = checked(concat!(
    home!(),
    "a=\"$2\"; d=\"$h/run\"; g=\"$d/daemon.log\"; ",
    "if ! e=\"$(mkdir -p \"$d\" 2>&1 && chmod 700 \"$d\" 2>&1)\"; then ",
    "echo started=0; echo exit=; echo log_begin=1; printf \"%s\" \"$e\"; echo; exit 0; fi; ",
    "if [ -f \"$g\" ]; then s=\"$(wc -c < \"$g\")\"; s=\"${s##*[!0-9]}\"; ",
    "if [ -n \"$s\" ] && [ \"$s\" -gt 10485760 ]; then mv -f \"$g\" \"$g.1\"; fi; fi; ",
    "p=\"$(\"$SHELL\" -lc \"printf smithagents_path=; printenv PATH\" </dev/null 2>/dev/null ",
    "| sed -n \"s/^smithagents_path=//p\" | tail -n 1)\"; [ -n \"$p\" ] || p=\"$PATH\"; ",
    "if [ -n \"$a\" ]; then set -- --listen \"$a\"; else set --; fi; ",
    "PATH=\"$p\" nohup \"$h/bin/smithagentsd\" --home \"$h\" --no-idle-exit \"$@\" ",
    "</dev/null >>\"$g\" 2>&1 & k=\"$!\"; ",
    "w=0; while [ \"$w\" -lt 50 ]; do ",
    running!(),
    "if [ \"$r\" = 1 ]; then echo started=1; printf \"lock=%s\" \"$l\"; echo; exit 0; fi; ",
    "if [ -n \"$k\" ] && ! kill -0 \"$k\" 2>/dev/null; then wait \"$k\"; x=\"$?\"; k=; ",
    "if [ \"$x\" != 3 ]; then echo started=0; printf \"exit=%s\" \"$x\"; echo; echo log_begin=1; ",
    "tail -c 8192 \"$g\" | tail -n 20; exit 0; fi; fi; ",
    "if sleep 0.2 2>/dev/null; then w=$((w+1)); else sleep 1; w=$((w+5)); fi; done; ",
    "echo started=0; echo exit=; echo log_begin=1; tail -c 8192 \"$g\" | tail -n 20",
));

#[cfg(all(test, unix))]
mod tests {
    //! The scripts run by this machine's `/bin/sh`, as `fake-ssh` runs a
    //! command: the environment cleared, then `HOME`, `PATH` and `LC_ALL=C`.
    //! A fake `ps` first on `PATH` answers for the process names, so what is
    //! tested is the script, not this machine's `ps`.

    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use smithagents_core::daemon::DaemonInfo;

    use super::*;
    use crate::remote::check::{parse_check, DaemonFound};

    struct Machine {
        scratch: tempfile::TempDir,
    }

    impl Machine {
        fn new() -> Self {
            let m = Self {
                scratch: tempfile::tempdir().unwrap(),
            };
            std::fs::create_dir_all(m.home()).unwrap();
            std::fs::create_dir_all(m.path("bin")).unwrap();
            // A login shell that reads no profile, as fake-ssh's.
            script(
                &m.path("login-sh"),
                "if [ \"$1\" = -lc ]; then shift; set -- -c \"$@\"; fi\nexec /bin/sh \"$@\"",
            );
            m
        }

        fn path(&self, name: &str) -> PathBuf {
            self.scratch.path().join(name)
        }

        /// The remote's `HOME`.
        fn home(&self) -> PathBuf {
            self.path("remote")
        }

        /// The daemon home, `~/.smithagents`.
        fn daemon_home(&self) -> PathBuf {
            self.home().join(".smithagents")
        }

        /// `ps -p <pid> -o comm=` prints `name` for `pid`, and nothing for
        /// any other: what `ps` prints for a pid that is gone.
        fn ps_names(&self, pid: u32, name: &str) {
            std::fs::write(self.path("comm"), format!("{name}\n")).unwrap();
            script(
                &self.path("bin").join("ps"),
                &format!(
                    "[ \"$1\" = -p ] && [ \"$3\" = -o ] && [ \"$4\" = comm= ] && [ $# = 4 ] \
                     || {{ echo \"fake ps: $*\" >&2; exit 2; }}\n\
                     if [ \"$2\" = {pid} ]; then cat {}; fi",
                    quoted(self.path("comm").to_str().unwrap())
                ),
            );
        }

        /// Writes `<daemon home>/bin/smithagentsd` as a script of `body`.
        fn program(&self, body: &str) {
            let bin = self.daemon_home().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            script(&bin.join("smithagentsd"), body);
        }

        fn lockfile(&self, text: &str) {
            let run = self.daemon_home().join("run");
            std::fs::create_dir_all(&run).unwrap();
            std::fs::write(run.join("daemon.json"), text).unwrap();
        }

        /// Runs `script` with `args`, as `sh -c '<script>' smithagents
        /// <args>`, and returns its standard output.
        fn run(&self, script: Script, args: &[&str]) -> String {
            let out = Command::new("/bin/sh")
                .arg("-c")
                .arg(script.as_str())
                .arg("smithagents")
                .args(args)
                .current_dir(self.home())
                .env_clear()
                .env("HOME", self.home())
                .env("SHELL", self.path("login-sh"))
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", self.path("bin").display()),
                )
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{:?}: {stderr}", out.status);
            assert!(!stderr.contains("fake ps"), "{stderr}");
            String::from_utf8(out.stdout).unwrap()
        }
    }

    fn quoted(text: &str) -> String {
        assert!(!text.contains('\''), "{text}");
        format!("'{text}'")
    }

    fn script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A lockfile naming `pid`, as the daemon writes it: one line.
    fn lockfile_of(pid: u32) -> String {
        format!(
            "{{\"pid\":{pid},\"port\":50123,\"token\":\"s3cr3t\",\"version\":\"0.1.0\",\
             \"tls\":{{\"port\":7443,\"fingerprint\":\"sha256:{}\"}}}}",
            "ab".repeat(32)
        )
    }

    #[test]
    fn a_daemon_is_known_by_its_name_on_macos_and_on_linux() {
        let m = Machine::new();
        // This test's own process stands for the daemon: it is alive, and
        // `kill -0` sends it nothing.
        let pid = std::process::id();
        let lock = lockfile_of(pid);
        m.lockfile(&lock);
        let running = |name: &str| {
            m.ps_names(pid, name);
            let out = m.run(CHECK_SCRIPT, &["~/.smithagents"]);
            (parse_check(&out).unwrap().running, out)
        };
        for name in [
            // macOS: the path it was started by.
            "/path/to/home/.smithagents/bin/smithagentsd",
            "/path with spaces/bin/smithagentsd",
            // Linux: the name, cut to 15 characters.
            "smithagentsd",
        ] {
            let (found, out) = running(name);
            let expected: DaemonInfo = serde_json::from_str(&lock).unwrap();
            assert_eq!(found, Some(expected), "{name}");
            assert!(out.contains(&format!("running=1\nlock={lock}\n")), "{out}");
        }
        for name in [
            "sleep",
            "/bin/sleep",
            "/path/to/not-smithagentsd",
            "/path/to/smithagentsd.old",
            "smithagentsd-old",
            // A pid that is gone by the time ps looks.
            "",
        ] {
            let (found, out) = running(name);
            assert_eq!(found, None, "{name:?}");
            assert!(out.ends_with("running=0\n"), "{out}");
            assert!(!out.contains("lock="), "{out}");
        }
    }

    #[test]
    fn a_lockfile_that_names_no_live_process_is_not_running() {
        let m = Machine::new();
        // Whatever ps would say, a pid that is not there is not asked about.
        m.ps_names(1, "smithagentsd");
        for lock in [
            // A pid no process has (above every system's limit).
            lockfile_of(2_000_000_000),
            "{\"port\":1}".to_owned(),
            "not json".to_owned(),
            String::new(),
        ] {
            m.lockfile(&lock);
            let out = m.run(CHECK_SCRIPT, &["~/.smithagents"]);
            assert_eq!(parse_check(&out).unwrap().running, None, "{lock}");
        }
    }

    #[test]
    fn the_version_is_one_line_or_the_daemon_is_unusable() {
        let m = Machine::new();
        let daemon = |m: &Machine| {
            let out = m.run(CHECK_SCRIPT, &["~/.smithagents"]);
            let line = out
                .lines()
                .find(|l| l.starts_with("daemon="))
                .unwrap()
                .to_owned();
            (parse_check(&out).unwrap().daemon, line)
        };
        assert_eq!(daemon(&m), (DaemonFound::Missing, "daemon=".to_owned()));
        m.program("echo \"smithagentsd 0.1.0 protocol 2\"");
        assert!(matches!(daemon(&m).0, DaemonFound::Found(_)));
        for body in [
            // Fails.
            "echo \"smithagentsd 0.1.0 protocol 2\"; exit 1",
            // Prints nothing.
            "exit 0",
            // Prints more than the version line, before or after it.
            "echo \"Welcome\"; echo \"smithagentsd 0.1.0 protocol 2\"",
            "echo \"smithagentsd 0.1.0 protocol 2\"; echo \"running=1\"",
            // An older daemon prints its usage.
            "echo \"usage: smithagentsd [--home <dir>]\"",
        ] {
            m.program(body);
            let (found, line) = daemon(&m);
            assert_eq!(found, DaemonFound::Unusable, "{body}");
            assert!(
                line == "daemon=unusable" || body.contains("usage"),
                "{line}"
            );
        }
        // It is asked with --version alone.
        m.program("if [ \"$*\" = --version ]; then echo \"smithagentsd 0.1.0 protocol 2\"; fi");
        assert!(matches!(daemon(&m).0, DaemonFound::Found(_)));
    }

    #[test]
    fn a_second_daemon_that_finds_the_home_taken_waits_for_the_first() {
        let m = Machine::new();
        let pid = std::process::id();
        m.ps_names(pid, "smithagentsd");
        // The daemon exits 3 at once, as one does when another holds the
        // home; that other one writes its lockfile a moment later.
        let lock_path = m.daemon_home().join("run").join("daemon.json");
        m.program(&format!(
            "(sleep 1; printf \"%s\" {} > {}) </dev/null >/dev/null 2>&1 &\nexit 3",
            quoted(&lockfile_of(pid)),
            quoted(lock_path.to_str().unwrap())
        ));
        let out = m.run(START_SCRIPT, &["~/.smithagents", ""]);
        assert!(
            out.starts_with(&format!("started=1\nlock={}\n", lockfile_of(pid))),
            "{out}"
        );
    }
}
