//! The two scripts the app runs on the daemon's machine, through
//! `sh -c '<script>' smithagents <arguments>` ([`super::Ssh::run`]).
//!
//! Each is one line of POSIX `sh`, a [`Script`] constant checked when it is
//! compiled: no single quote, no backslash, no exclamation mark, no line
//! break. It travels in single quotes, read first by the owner's login
//! shell: POSIX shells, `fish`, and `csh` and `tcsh` (which read `!` as a
//! history event even inside single quotes) then all hand it to `sh` as it
//! is. A script is a fixed text. What varies, the home and the listen
//! address, reaches it only as a positional argument, used only inside
//! double quotes: never through `eval`, never unquoted, never as a command's
//! name. A line is printed with `printf "key=%s" "$v"; echo`, so no value is
//! ever read as a format.
//!
//! Both read the same in this machine's `/bin/sh` (bash in its POSIX mode),
//! in a Linux `dash`, in ksh93 and in `zsh --emulate sh` (the tests run all
//! four), and in busybox's `sh` (run by hand on a Linux machine): no
//! `local`, `[[`, arrays, `echo -n`, `$'…'`, `source` or `pipefail`. What a
//! reader might take for a difference:
//! - `${h#??}` drops the `~/` a `case` pattern matched: `~` written in the
//!   word of `${h#~/}` would be expanded by the shell itself.
//! - `${l#*pid?:}` and `${p%%,*}` (patterns in a parameter expansion, inside
//!   double quotes) take what follows the lockfile's first `"pid":` up to
//!   its comma, the key the daemon writes first. It must be digits alone,
//!   read one character at a time by a `case` (`digits!`), before `[ "$p"
//!   -gt 1 ]` reads it as a number: ksh93 reads that operand as arithmetic,
//!   where `a[$(…)]` would run a command. The test then refuses 0, 1 and an
//!   overflow, with an error the shells keep to it.
//! - `[ "$(wc -c < f)" -gt N ]`: both shells read a number with blanks
//!   around it, as macOS's `wc` prints it.
//! - A line break for a `case` pattern is made as `$(printf x; echo; printf
//!   x)` with both `x` dropped: there is no `\n` to write.
//! - The pid of the daemon started in the background is `jobs -p`'s, sent
//!   to a file (`$!` holds a `!`); a builtin sent to a file runs in the
//!   script's own shell, so it lists that shell's job. `wait <pid>` then
//!   gives the exit code of a job that ended before it was asked: bash keeps
//!   it for its background jobs, dash and ksh93 for their jobs. zsh prints a
//!   job line (`[1]  + 4242 running    nohup …`) there, not a pid: what
//!   `jobs -p` prints is taken only when it is digits alone, else the start
//!   does not watch for the daemon's end and waits for its lockfile (one
//!   that ended is then "still starting" after 10 s, never a false "did not
//!   start").
//! - The daemon is started inside `if …; then … & else … & fi` (`launch!`):
//!   an `if` is no subshell, so the job is the script's own shell's, as
//!   `jobs -p` needs. No `;` follows a `&`, which some shells refuse.
//! - `x="$(…)" && …` goes on only when the command succeeded: an
//!   assignment with a command substitution has that command's status.
//! - A question that might never answer is asked through the machine's own
//!   `timeout`, never a watcher of the script's own: with no `$!`, a job is
//!   reached only by `%%`. dash signals `%%` as a process group, which
//!   there is none of without job control, so nothing is reached; zsh does
//!   not reach a subshell's job by it either; and bash loses the status of
//!   a subshell's job that has ended.
//! - `dd ibs=1 count=4096` reads at most 4 KiB, one byte at a time, so a
//!   pipe's short reads cannot cut it early (POSIX `head` has no `-c`).
//! - `sleep 0.2` is not POSIX: when that `sleep` refuses it, `sleep 1`
//!   stands for five of them, so the wait is 10 s either way.
//! - A process's name is the line of `/proc/<pid>/comm` (Linux: the name
//!   of the file it runs, cut to 15 characters), read with `read -r` where
//!   that file can be read: busybox's `ps` has no `-p`. Elsewhere `ps -p
//!   <pid> -o comm=` prints the path a process was started by (macOS). A
//!   daemon is `smithagentsd` or ends in `/smithagentsd`. A `read` whose
//!   file went away keeps its complaint inside `{ …; } 2>/dev/null`, which
//!   zsh needs: it prints a failed redirection's error past a `2>` of the
//!   same command.

use super::ssh::Script;

/// A script for a constant: a compile error when it cannot travel in single
/// quotes.
const fn checked(text: &'static str) -> Script {
    match Script::new(text) {
        Ok(script) => script,
        Err(_) => panic!(
            "a script must be one line with no single quote, no backslash and no exclamation mark"
        ),
    }
}

/// `h`: the daemon home, the first argument, `~/` at its start expanded
/// against `$HOME`.
macro_rules! home {
    () => {
        "h=\"$1\"; case \"$h\" in \"~/\"*) h=\"$HOME/${h#??}\";; esac; "
    };
}

/// `t=1` when `q` is one or more digits and nothing else, else `t` empty;
/// `q` is used up. It reads `q` one character at a time with `case`, so
/// nothing in it is ever evaluated: ksh93 reads an operand of `[ … -gt 1 ]`
/// as arithmetic, where a subscript such as `a[$(…)]` runs a command.
macro_rules! digits {
    () => {
        "t=; while [ -n \"$q\" ]; do case \"$q\" in \
         [0123456789]*) q=\"${q#?}\"; t=1;; *) q=; t=;; esac; done; "
    };
}

/// `r=1`, and the lockfile's one line in `l`, when the lockfile in `h` names
/// a process that is alive (`kill -0`, which sends it nothing) and named
/// `smithagentsd`; else `r=0`. A pid another program has now is never taken
/// for the daemon. At most 4 KiB of the file are read, and a file longer
/// than that is no daemon's lockfile. The pid must be digits alone (see
/// `digits!`) before anything reads it as a number. The name is the one
/// line of `/proc/<pid>/comm` where that can be read (Linux, busybox's
/// included, whose `ps` has no `-p`), else what `ps -p <pid> -o comm=`
/// prints (macOS).
macro_rules! running {
    () => {
        concat!(
            "r=0; l=; f=\"$h/run/daemon.json\"; \
             if [ -f \"$f\" ]; then l=\"$(dd if=\"$f\" bs=4097 count=1 2>/dev/null)\"; \
             p=\"${l#*pid?:}\"; p=\"${p%%,*}\"; t=; \
             if [ \"${#l}\" -le 4096 ]; then q=\"$p\"; ",
            digits!(),
            "fi; \
             if [ -n \"$t\" ] && [ \"$p\" -gt 1 ] 2>/dev/null && kill -0 \"$p\" 2>/dev/null; then \
             c=; if [ -r \"/proc/$p/comm\" ]; then { read -r c < \"/proc/$p/comm\"; } 2>/dev/null; \
             else c=\"$(ps -p \"$p\" -o comm= 2>/dev/null)\"; fi; \
             case \"$c\" in smithagentsd|*/smithagentsd) r=1;; esac; fi; fi; "
        )
    };
}

/// `lg=1` when logind says this user lingers: `busctl` reads the `Linger`
/// property of `user/_<uid>` (`id -u`'s answer, inside the object's path in
/// double quotes), exits 0 and prints `b true`. `lg=0` when it prints `b
/// false`; else `lg` is empty (no `busctl`, no answer, a failure, anything
/// else). It only reads: nothing on the machine changes.
///
/// The question is asked through the machine's own `timeout`, as `timeout
/// -k 1 3` (SIGTERM after 3 s, SIGKILL 1 s later), and one it ends is "no":
/// `busctl`'s own `--timeout=2` bounds only its call on the bus. A machine
/// has a usable `timeout` (`tm`, the path its `command -v` prints, used
/// only inside double quotes) when `timeout -k 1 3 true` succeeds there; an
/// older one that does not take `-k` counts as none. With none, `lg` stays
/// empty and nothing is asked: on a machine with systemd but no usable
/// `timeout`, a lingering user's daemon is started inside the session.
macro_rules! lingers {
    () => {
        "lg=; tm=\"$(command -v timeout)\"; \
         if [ -n \"$tm\" ] && \"$tm\" -k 1 3 true </dev/null >/dev/null 2>&1; then \
         la=\"$(\"$tm\" -k 1 3 busctl --timeout=2 get-property org.freedesktop.login1 \
         \"/org/freedesktop/login1/user/_$(id -u 2>/dev/null)\" org.freedesktop.login1.User \
         Linger </dev/null 2>/dev/null)\" && \
         case \"$la\" in \"b true\") lg=1;; \"b false\") lg=0;; esac; fi; "
    };
}

/// The daemon's launch in the background, with `p` (the login shell's
/// `PATH`), `h`, `g`, `lg` and `tm` (see `lingers!`) and the arguments after
/// `--no-idle-exit` set. Where this user lingers (`lg=1`), the machine has a
/// `systemd-run` (`sr`, the path its own `command -v` prints, used only
/// inside double quotes) and `systemd-run --user --scope --quiet -- true`
/// succeeds through `timeout -k 1 3` (one that `timeout` ends is "no"), the
/// daemon's command line runs after `"$sr" --user --scope --quiet --`: in a
/// scope of the user's own service manager, which outlives the session.
/// Anywhere else it is the command line as built, inside the session.
/// `systemd-run --scope` execs the command in its own process, so `jobs -p`
/// gives the daemon's pid either way and `running!` its name. The launch
/// itself is not under `timeout`, so a manager that stops answering between
/// the probe and the launch leaves that `systemd-run` waiting inside the
/// session: the start answers "still starting", and the next start's probe
/// is cut and launches directly.
macro_rules! launch {
    () => {
        "sr=; if [ \"$lg\" = 1 ]; then sr=\"$(command -v systemd-run)\"; fi; \
         if [ -n \"$sr\" ] && \"$tm\" -k 1 3 \"$sr\" --user --scope --quiet -- true \
         </dev/null >/dev/null 2>&1; \
         then PATH=\"$p\" \"$sr\" --user --scope --quiet -- \
         nohup \"$h/bin/smithagentsd\" --home \"$h\" --no-idle-exit \"$@\" \
         </dev/null >>\"$g\" 2>&1 & \
         else PATH=\"$p\" nohup \"$h/bin/smithagentsd\" --home \"$h\" --no-idle-exit \"$@\" \
         </dev/null >>\"$g\" 2>&1 & fi; "
    };
}

/// The check: the home as the owner typed it (`$1`). It prints, after
/// whatever a login script printed, `smithagents_check=1`, then `os=` and
/// `arch=` (`uname -s`, `uname -m`), `user_home=`, `home=` (the daemon
/// home, expanded), `daemon=` (the one line `<home>/bin/smithagentsd
/// --version` printed, of the first 4 KiB it printed; empty when there is
/// none; `unusable` when it fails, prints nothing or more than one line),
/// `running=` (see `running!`) and, with `running=1` only, `lock=` and the
/// lockfile's line.
pub const CHECK_SCRIPT: Script = checked(concat!(
    home!(),
    "n=\"$(printf x; echo; printf x)\"; n=\"${n#x}\"; n=\"${n%x}\"; ",
    "echo smithagents_check=1; ",
    "printf \"os=%s\" \"$(uname -s)\"; echo; ",
    "printf \"arch=%s\" \"$(uname -m)\"; echo; ",
    "printf \"user_home=%s\" \"$HOME\"; echo; ",
    "printf \"home=%s\" \"$h\"; echo; ",
    "b=\"$h/bin/smithagentsd\"; v=; if [ -e \"$b\" ]; then ",
    "v=\"$({ \"$b\" --version </dev/null 2>/dev/null || echo unusable; } ",
    "| dd ibs=1 count=4096 2>/dev/null)\"; ",
    "case \"$v\" in \"\"|*\"$n\"*) v=unusable;; esac; fi; ",
    "printf \"daemon=%s\" \"$v\"; echo; ",
    running!(),
    "echo \"running=$r\"; if [ \"$r\" = 1 ]; then printf \"lock=%s\" \"$l\"; echo; fi",
));

/// The start: the home as typed (`$1`) and the listen address (`$2`, empty
/// for none).
///
/// A daemon of this home that runs already (see `running!`) is answered at
/// once with `started=1` and `lock=` with its lockfile's line: nothing is
/// started and no log is moved. Otherwise it makes `<home>/run` (0700); when
/// that fails it prints `started=0`, `exit=` with the failing command's
/// status, `log_begin=1` and that command's own message, since waiting would
/// not change it. It moves `run/daemon.log` to `daemon.log.1` when it is
/// over 10 MiB, takes `PATH` from the marker line it has the owner's login
/// shell print on a line of its own (`"$SHELL" -lc`; nothing else that
/// shell prints is read, and its own `PATH` stays when that fails), and runs
/// `<home>/bin/smithagentsd --home <home> --no-idle-exit [--listen
/// <address>]` in the background, with all three of its descriptors away
/// from the session (stdin from `/dev/null`, output appended to
/// `run/daemon.log`), so `ssh` returns while it runs.
///
/// Where logind says this user lingers and `systemd-run --user --scope`
/// works there (`lingers!`, `launch!`), that command line runs after
/// `systemd-run --user --scope --quiet --`, leaving the session's scope for
/// one of the user's own service manager, which lingering keeps after the
/// last session ends: the daemon outlives the session even where logind
/// ends a session's processes at logout. Anywhere else it runs inside the
/// session, as it always did, which it outlives wherever logind does not end
/// a session's processes (most distributions' default). Where logind ends a
/// session's processes and the user does not linger, the daemon ends with
/// the session; once the user lingers (`loginctl enable-linger`, which
/// systemd's default policy lets a user turn on for themselves; where
/// polkit is missing or stricter it needs root), the next start puts the
/// daemon in the scope. Both questions are asked through the machine's own
/// `timeout -k 1 3`, so neither holds the start up for more than 4 s, and
/// both together for about 7 s at most, not 8: when the first is cut the
/// second is not asked, so only a `busctl` that answers just inside its 3 s
/// can be followed by a probe that is cut. One that does not answer in time
/// is "no". A machine without a usable `timeout` is asked neither: there,
/// with systemd, a lingering user's daemon is started inside the session.
/// Nothing here runs `loginctl`, needs root, installs a service or changes
/// a setting, and the answer is the same either way. It runs under
/// `nohup`, but that is not what lets it outlive the session: the daemon
/// sets its own handler for SIGHUP, which ends it in order, and it gets no
/// SIGHUP because `ssh -T` gives the session no terminal. Nothing should
/// rely on `nohup`.
///
/// It then waits up to 10 s for a lockfile that names a running daemon and
/// prints `started=1` and `lock=` with its line. When the daemon ends first
/// with code 3, another holds the home: it waits for that one's lockfile the
/// same way. Any other end prints `started=0`, `exit=<code>`, `log_begin=1`
/// and the log's last 20 lines (of its last 8 KiB). No lockfile in time
/// prints the same with `exit=` empty: a daemon still starting, or one whose
/// end could not be watched (its shell's `jobs -p` gave no pid alone), and
/// nothing else. The lockfile's line is printed on its standard output
/// only, never into the log.
pub const START_SCRIPT: Script = checked(concat!(
    home!(),
    "a=\"$2\"; d=\"$h/run\"; g=\"$d/daemon.log\"; ",
    running!(),
    "if [ \"$r\" = 1 ]; then echo started=1; printf \"lock=%s\" \"$l\"; echo; exit 0; fi; ",
    "e=\"$(mkdir -p \"$d\" 2>&1 && chmod 700 \"$d\" 2>&1)\" || { x=\"$?\"; ",
    "echo started=0; printf \"exit=%s\" \"$x\"; echo; echo log_begin=1; ",
    "printf \"%s\" \"${e:-the folder $d could not be made}\"; echo; exit 0; }; ",
    "if [ -f \"$g\" ] && [ \"$(wc -c < \"$g\")\" -gt 10485760 ] 2>/dev/null; then ",
    "mv -f \"$g\" \"$g.1\"; fi; ",
    "p=\"$(\"$SHELL\" -lc \"echo; printf smithagents_path=; printenv PATH\" </dev/null 2>/dev/null ",
    "| sed -n \"s/^smithagents_path=//p\" | tail -n 1)\"; [ -n \"$p\" ] || p=\"$PATH\"; ",
    "if [ -n \"$a\" ]; then set -- --listen \"$a\"; else set --; fi; ",
    lingers!(),
    launch!(),
    "j=\"$d/start.$$\"; jobs -p > \"$j\"; k=\"$(cat \"$j\")\"; rm -f \"$j\"; ",
    "q=\"$k\"; ",
    digits!(),
    "[ -n \"$t\" ] || k=; ",
    "w=0; while [ \"$w\" -lt 50 ]; do ",
    running!(),
    "if [ \"$r\" = 1 ]; then echo started=1; printf \"lock=%s\" \"$l\"; echo; exit 0; fi; ",
    "if [ -n \"$k\" ]; then if kill -0 \"$k\" 2>/dev/null; then :; else ",
    "wait \"$k\"; x=\"$?\"; k=; case \"$x\" in 3) ;; *) ",
    "echo started=0; printf \"exit=%s\" \"$x\"; echo; echo log_begin=1; ",
    "tail -c 8192 \"$g\" | tail -n 20; exit 0;; esac; fi; fi; ",
    "if sleep 0.2 2>/dev/null; then w=$((w+1)); else sleep 1; w=$((w+5)); fi; done; ",
    "echo started=0; echo exit=; echo log_begin=1; tail -c 8192 \"$g\" | tail -n 20",
));

#[cfg(all(test, unix))]
mod tests {
    //! The scripts as the owner's machine runs them, on a fake one in a
    //! scratch folder. A login shell (`/bin/sh` unless a test names another)
    //! gets the exact remote command, `sh -c '<script>' smithagents <words>`,
    //! with the environment cleared, then `HOME`, `SHELL` (a login shell that
    //! reads no profile), `PATH=<fake bin>:/usr/bin:/bin` and `LC_ALL=C`, as
    //! `fake-ssh` runs one. The `sh` on that `PATH` is the shell under test:
    //! this machine's `/bin/sh` (bash in its POSIX mode) and, where they are
    //! installed, `/bin/dash` (Linux's), `/bin/ksh` (ksh93) and `/bin/zsh
    //! --emulate sh`. A fake `ps` there answers as macOS's, as Linux's or as
    //! busybox's does, so what is tested is the script, not this machine's
    //! `ps`. This machine has no `/proc`: the branch that reads a name from
    //! `/proc/<pid>/comm` is run with the script's `/proc` replaced by a
    //! folder of the fake machine.
    //!
    //! This test process stands for a running daemon where one is needed:
    //! it is alive, and `kill -0` sends it nothing. A stand-in daemon lives
    //! only while the machine's `hold` file does (a minute at most), so none
    //! outlives its test.
    //!
    //! `timeout`, `busctl` and `systemd-run` are stand-ins first on the fake
    //! machine's `PATH` where a test says so ([`Machine::systemd`]); this
    //! machine has none of them. On a Linux machine with systemd where the
    //! test user lingers, a start with no stand-ins would ask that machine's
    //! real `busctl` (a read) through its real `timeout`, and its real
    //! `systemd-run --user` probe would fail: the fake machine's environment
    //! is cleared, so there is no `XDG_RUNTIME_DIR` (nor
    //! `DBUS_SESSION_BUS_ADDRESS`) to reach the user's own bus by. The start
    //! then goes on as before, which is harmless.

    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use smithagents_core::daemon::DaemonInfo;

    use super::*;
    use crate::remote::check::{parse_check, DaemonFound};
    use crate::remote::ops::parse_start;
    use crate::remote::ssh::{quote, remote_command, ShellWord};
    use crate::remote::RemoteError;

    /// What `sh` is on the fake machine, as the command its stand-in execs:
    /// this machine's `/bin/sh`, and each of `/bin/dash`, `/bin/ksh` and
    /// `/bin/zsh --emulate sh` that is installed.
    fn shells() -> Vec<&'static str> {
        ["/bin/sh", "/bin/dash", "/bin/ksh", "/bin/zsh --emulate sh"]
            .into_iter()
            .filter(|shell| Path::new(shell.split(' ').next().unwrap()).exists())
            .collect()
    }

    /// This machine's own `timeout` in the system folders the fake
    /// machine's `PATH` keeps (`/usr/bin`, `/bin`), if it has one: Linux's
    /// coreutils, never macOS.
    fn system_timeout() -> Option<&'static str> {
        ["/usr/bin/timeout", "/bin/timeout"]
            .into_iter()
            .find(|path| Path::new(path).exists())
    }

    /// Whether `jobs -p` in `shell` prints the background job's pid alone.
    /// zsh prints a job line (`[1]  + 4242 running    nohup …`): the start
    /// then does not watch for the daemon's end, and a daemon that ends
    /// before its lockfile is "still starting" after the wait, never a
    /// false "did not start".
    fn watches_its_job(shell: &str) -> bool {
        !shell.contains("zsh")
    }

    /// Whether the fake machine's `sleep` is the one `shell` runs. ksh93's
    /// is a builtin: with it, the start's wait is a real 10 s, which no test
    /// waits.
    fn sleeps_with_the_fake(shell: &str) -> bool {
        !shell.contains("ksh")
    }

    /// How the fake `ps -p <pid> -o comm=` answers.
    #[derive(Debug, Clone, Copy)]
    enum Ps {
        /// The path the process was started by.
        MacOs,
        /// The name of the file it runs, cut to 15 characters.
        Linux,
    }

    struct Machine {
        scratch: tempfile::TempDir,
        shell: &'static str,
    }

    impl Machine {
        fn new(shell: &'static str) -> Self {
            let m = Self {
                scratch: tempfile::tempdir().unwrap(),
                shell,
            };
            std::fs::create_dir_all(m.home()).unwrap();
            std::fs::create_dir_all(m.path("bin")).unwrap();
            std::fs::write(m.path("hold"), "").unwrap();
            script(&m.path("bin").join("sh"), &format!("exec {shell} \"$@\""));
            // A login shell that reads no profile, as fake-ssh's.
            m.login_shell(
                "if [ \"$1\" = -lc ]; then shift; set -- -c \"$@\"; fi\nexec /bin/sh \"$@\"",
            );
            // No process is known until a test says one is.
            script(&m.path("bin").join("ps"), "exit 1");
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

        /// `ps -p <pid> -o comm=` answers, for `pid` only, as `ps` says a
        /// process started as `started_as`; for any other pid, nothing and
        /// exit 1, as for a pid that is gone. Any other arguments fail.
        fn ps_says(&self, pid: u32, started_as: &str, ps: Ps) {
            std::fs::write(self.path("started-as"), started_as).unwrap();
            let answer = match ps {
                Ps::MacOs => "printf \"%s\\n\" \"$s\"",
                Ps::Linux => "n=${s##*/}; printf \"%.15s\\n\" \"$n\"",
            };
            script(
                &self.path("bin").join("ps"),
                &format!(
                    "[ \"$1\" = -p ] && [ \"$3\" = -o ] && [ \"$4\" = comm= ] && [ $# = 4 ] \
                     || {{ echo \"fake ps: $*\" >&2; exit 2; }}\n\
                     [ \"$2\" = {pid} ] || exit 1\n\
                     s=$(cat {})\n{answer}",
                    quoted(self.path("started-as"))
                ),
            );
        }

        /// This test's process is the daemon of `home`, as macOS's `ps`
        /// would say it.
        fn this_process_is_the_daemon_of(&self, home: &Path) {
            let started_as = home.join("bin").join("smithagentsd");
            self.ps_says(std::process::id(), started_as.to_str().unwrap(), Ps::MacOs);
        }

        /// `ps` refuses `-p`, as busybox's does (Alpine's `ps`).
        fn ps_refuses_p(&self) {
            script(
                &self.path("bin").join("ps"),
                "for a in \"$@\"; do case \"$a\" in -p*) \
                 echo \"ps: invalid option -- 'p'\" >&2; exit 1;; esac; done\n\
                 echo \"fake ps: $*\" >&2; exit 2",
            );
        }

        /// `jobs` in the fake machine's `sh` prints `text`, whatever it is
        /// asked: a function the stand-in `sh` defines before the script,
        /// which a function's name takes over a builtin's.
        fn jobs_prints(&self, text: &str) {
            let answer = self.path("jobs-answer");
            std::fs::write(&answer, text).unwrap();
            script(
                &self.path("bin").join("sh"),
                &format!(
                    "[ \"$1\" = -c ] || {{ echo \"stand-in sh: $*\" >&2; exit 2; }}\n\
                     s=\"$2\"; shift 2\n\
                     exec {} -c \"jobs() {{ cat {}; }}; $s\" \"$@\"",
                    self.shell,
                    quoted(&answer)
                ),
            );
        }

        /// `sleep` on the fake machine takes no time: a wait of 50 ticks
        /// passes at once.
        fn instant_sleep(&self) {
            self.fake_sleep("exit 0");
        }

        /// A systemd machine, as far as the start asks one. Each stand-in
        /// first appends its arguments to `<its name>.calls` (one line a
        /// call; see [`Machine::calls`]).
        ///
        /// - `timeout` bounds its child as coreutils' `timeout -k 1 3`
        ///   does (see [`Machine::timeout_stand_in`]).
        /// - `busctl` answers logind's `Linger` property of this user
        ///   (`user/_<uid>`, asked with `--timeout=2`) with `b true` or `b
        ///   false` as `linger` says, and exits 1, printing nothing, for
        ///   anything else or when `linger` is `None`.
        /// - `systemd-run` wants `--user --scope --quiet --` first, then
        ///   exits 1 unless `scope_works`; else it writes its own pid to
        ///   `systemd-run.pid` and execs the rest, as `systemd-run --scope`
        ///   runs a command in its own process.
        fn systemd(&self, linger: Option<bool>, scope_works: bool) {
            self.timeout_stand_in();
            let answer = match linger {
                Some(true) => "echo \"b true\"",
                Some(false) => "echo \"b false\"",
                None => "exit 1",
            };
            self.stand_in_program(
                "busctl",
                &format!(
                    "[ $# = 6 ] && [ \"$*\" = {} ] || exit 1\n{answer}",
                    quoted(self.linger_question())
                ),
            );
            let runs = if scope_works {
                format!(
                    "printf \"%s\" \"$$\" > {}\nshift 4\nexec \"$@\"",
                    quoted(self.path("systemd-run.pid"))
                )
            } else {
                "exit 1".to_owned()
            };
            self.stand_in_program(
                "systemd-run",
                &format!("[ \"$1 $2 $3 $4\" = \"--user --scope --quiet --\" ] || exit 2\n{runs}"),
            );
        }

        /// The arguments of `busctl` that ask logind whether this user
        /// lingers.
        fn linger_question(&self) -> String {
            let uid = std::fs::metadata(self.scratch.path()).unwrap().uid();
            format!(
                "--timeout=2 get-property org.freedesktop.login1 \
                 /org/freedesktop/login1/user/_{uid} org.freedesktop.login1.User Linger"
            )
        }

        /// `<name>` on the fake machine's `PATH`: a script that appends
        /// its arguments to `<name>.calls`, then runs `body`.
        fn stand_in_program(&self, name: &str, body: &str) {
            script(
                &self.path("bin").join(name),
                &format!(
                    "printf \"%s\\n\" \"$*\" >> {}\n{body}",
                    quoted(self.path(&format!("{name}.calls")))
                ),
            );
        }

        /// What the stand-in `name` was called with, a line a call, in
        /// order.
        fn calls(&self, name: &str) -> Vec<String> {
            std::fs::read_to_string(self.path(&format!("{name}.calls"))).map_or_else(
                |_| Vec::new(),
                |text| text.lines().map(str::to_owned).collect(),
            )
        }

        /// A `timeout` that takes `-k 1 3` alone, as coreutils' `timeout
        /// -k 1 3` runs its command: SIGTERM after 3 s, SIGKILL 1 s later
        /// if it is still there, exit 124 when the time ran out (137 when
        /// SIGKILL ended it), else the command's own status. This machine
        /// has no `timeout` to exec, so the stand-in does the wait itself:
        /// a watcher sleeps the real 3 s (`/bin/sleep 3`, then `1`, waited
        /// for so that a SIGTERM to the watcher ends its sleep too) and
        /// signals the command. Once the command has ended, the watcher is
        /// ended and waited for, so the stand-in leaves no process behind.
        /// The tests time each start and look for the hung process
        /// afterwards, so the bound they see is a real one. The stand-in
        /// writes its own pid, its watcher's and each of the watcher's
        /// sleeps' to `timeout.pids`, one a line, so a test can see that
        /// none of them outlived the start ([`Machine::left_running`]).
        /// Anything but `-k 1 3` is refused as a usage error (125).
        fn timeout_stand_in(&self) {
            let ended = quoted(self.path("timeout.ended"));
            let pids = quoted(self.path("timeout.pids"));
            self.stand_in_program(
                "timeout",
                &format!(
                    "[ \"$1 $2 $3\" = \"-k 1 3\" ] || {{ echo \"fake timeout: $*\" >&2; exit 125; }}\n\
                     shift 3\n\
                     printf \"%s\\n\" \"$$\" >> {pids}\n\
                     \"$@\" &\n\
                     c=$!\n\
                     f={ended}.$$\n\
                     (trap 'kill \"$z\" 2>/dev/null; wait \"$z\"; exit 0' TERM\n\
                     /bin/sleep 3 & z=$!; printf \"%s\\n\" \"$z\" >> {pids}; wait \"$z\"\n\
                     kill -s TERM \"$c\" 2>/dev/null || exit 0\n\
                     : > \"$f\"\n\
                     /bin/sleep 1 & z=$!; printf \"%s\\n\" \"$z\" >> {pids}; wait \"$z\"\n\
                     kill -s KILL \"$c\" 2>/dev/null) </dev/null >/dev/null 2>&1 &\n\
                     w=$!\n\
                     printf \"%s\\n\" \"$w\" >> {pids}\n\
                     wait \"$c\"; s=$?\n\
                     kill \"$w\" 2>/dev/null; wait \"$w\"\n\
                     if [ -e \"$f\" ]; then rm -f \"$f\"; [ \"$s\" = 137 ] || s=124; fi\n\
                     exit \"$s\""
                ),
            );
        }

        /// No `timeout` on the machine.
        fn no_timeout(&self) {
            std::fs::remove_file(self.path("bin").join("timeout")).unwrap();
        }

        /// An older `timeout`, which does not take `-k`: it refuses it as
        /// coreutils' did before it had it, and runs anything else
        /// unbounded.
        fn timeout_refuses_k(&self) {
            self.stand_in_program(
                "timeout",
                "case \"$1\" in -k*) echo \"timeout: invalid option -- k\" >&2; exit 125;; esac\n\
                 shift\nexec \"$@\"",
            );
        }

        /// `busctl` prints `b true` and then never ends, ignoring SIGTERM:
        /// only SIGKILL ends it, and what it printed must not count. It
        /// writes its pid to `hung.pid`.
        fn busctl_hangs(&self) {
            self.stand_in_program(
                "busctl",
                &format!(
                    "trap \"\" TERM\nprintf \"%s\" \"$$\" > {}\necho \"b true\"\nexec /bin/sleep 30",
                    quoted(self.path("hung.pid"))
                ),
            );
        }

        /// `systemd-run`'s probe never ends (SIGTERM ends it). It writes
        /// its pid to `hung.pid`.
        fn probe_hangs(&self) {
            self.stand_in_program(
                "systemd-run",
                &format!(
                    "printf \"%s\" \"$$\" > {}\nexec /bin/sleep 30",
                    quoted(self.path("hung.pid"))
                ),
            );
        }

        /// The pids still there of the process that wrote `hung.pid` and of
        /// every process the stand-in `timeout` wrote to `timeout.pids`
        /// (`kill -0`, which sends nothing).
        fn left_running(&self) -> Vec<String> {
            let text = |name: &str| std::fs::read_to_string(self.path(name)).unwrap_or_default();
            let (hung, started) = (text("hung.pid"), text("timeout.pids"));
            hung.lines()
                .chain(started.lines())
                .filter(|line| {
                    let pid = rustix::process::Pid::from_raw(line.trim().parse().unwrap());
                    rustix::process::test_kill_process(pid.unwrap()).is_ok()
                })
                .map(str::to_owned)
                .collect()
        }

        /// The pid `systemd-run` last ran a command in, if it ran one.
        fn systemd_run_pid(&self) -> Option<String> {
            std::fs::read_to_string(self.path("systemd-run.pid")).ok()
        }

        /// `<home>/bin/smithagentsd` is a script of `body`.
        fn program(&self, home: &Path, body: &str) {
            let bin = home.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            script(&bin.join("smithagentsd"), body);
        }

        /// A stand-in daemon in `home`: it says its version; started, it
        /// writes its arguments to `smithagentsd.args` beside it (one per
        /// line), its `PATH` to `smithagentsd.path`, its own pid to
        /// `smithagentsd.pid` (its lockfile names this test's process, so
        /// the lockfile says nothing of who launched it) and a line to
        /// `smithagentsd.launches`, then a lockfile naming this test's
        /// process, and stays while `hold` is there.
        fn stand_in(&self, home: &Path) {
            self.program(
                home,
                &format!(
                    "if [ \"$1\" = --version ]; then echo \"smithagentsd 0.1.0 protocol 2\"; exit 0; fi\n\
                     printf \"%s\\n\" \"$@\" > \"$0.args\"\n\
                     printf \"%s\" \"$PATH\" > \"$0.path\"\n\
                     printf \"%s\" \"$$\" > \"$0.pid\"\n\
                     echo launched >> \"$0.launches\"\n\
                     printf \"%s\" {} > \"$2/run/daemon.json\"\n\
                     {}",
                    quoted(lockfile_of(std::process::id())),
                    self.stay()
                ),
            );
        }

        /// What a stand-in that stays alive runs: rounds of the real
        /// `/bin/sleep` while `hold` is there, a minute at most.
        fn stay(&self) -> String {
            format!(
                "n=0; while [ -e {} ] && [ $n -lt 600 ]; do /bin/sleep 0.1; n=$((n+1)); done",
                quoted(self.path("hold"))
            )
        }

        fn launches(&self, home: &Path) -> usize {
            std::fs::read_to_string(home.join("bin").join("smithagentsd.launches"))
                .map_or(0, |text| text.lines().count())
        }

        fn started_args(&self, home: &Path) -> Vec<String> {
            let args = std::fs::read_to_string(home.join("bin").join("smithagentsd.args"));
            args.unwrap().lines().map(str::to_owned).collect()
        }

        fn started_path(&self, home: &Path) -> String {
            std::fs::read_to_string(home.join("bin").join("smithagentsd.path")).unwrap()
        }

        /// The pid of the stand-in daemon last started in `home`.
        fn started_pid(&self, home: &Path) -> String {
            std::fs::read_to_string(home.join("bin").join("smithagentsd.pid")).unwrap()
        }

        fn lockfile(&self, home: &Path, text: &str) {
            let run = home.join("run");
            std::fs::create_dir_all(&run).unwrap();
            std::fs::write(run.join("daemon.json"), text).unwrap();
        }

        /// The remote's `SHELL`, for `"$SHELL" -lc`, is a script of `body`.
        fn login_shell(&self, body: &str) {
            script(&self.path("login-sh"), body);
        }

        /// `sleep` on the fake machine's `PATH` is a script of `body`.
        fn fake_sleep(&self, body: &str) {
            script(&self.path("bin").join("sleep"), body);
        }

        /// `script` with `args` through this machine's `/bin/sh` as the
        /// login shell: its standard output.
        fn run(&self, script: Script, args: &[&str]) -> String {
            self.run_in(&["/bin/sh"], script, args)
        }

        /// The remote command for `script` and `args`, run by the login
        /// shell `login` (a program and its options) with `-c`.
        fn run_in(&self, login: &[&str], script: Script, args: &[&str]) -> String {
            let words: Vec<ShellWord> = args.iter().map(|a| ShellWord::new(a).unwrap()).collect();
            self.run_command(login, &remote_command(&script, &words))
        }

        /// A script's `text` changed by a test, with `args`, as
        /// [`Machine::run`] runs a script.
        fn run_text(&self, text: &str, args: &[&str]) -> String {
            let mut command = format!("sh -c {} smithagents", quote(text).unwrap());
            for arg in args {
                command.push(' ');
                command.push_str(&quote(arg).unwrap());
            }
            self.run_command(&["/bin/sh"], &command)
        }

        /// `command` run by the login shell `login` with `-c`, as `sshd`
        /// runs one: its standard output.
        fn run_command(&self, login: &[&str], command: &str) -> String {
            self.warm_questions();
            let out = self.login(login, command).output().unwrap();
            self.answer(login, out.status, &out.stdout, &out.stderr)
        }

        /// The stand-ins a 3 s `timeout` runs, `busctl` and `systemd-run`,
        /// are run once (see [`warm`]) as they are now, just before the
        /// fake machine runs anything: the ones a test replaced or took
        /// away before then are never run.
        fn warm_questions(&self) {
            self.warm_bin(&["busctl", "systemd-run"]);
        }

        /// Each of `names` that is in the fake machine's `bin` is run once
        /// (see [`warm`]).
        fn warm_bin(&self, names: &[&str]) {
            for name in names {
                let path = self.path("bin").join(name);
                if path.exists() {
                    warm(&path);
                }
            }
        }

        /// The login shell `login` set to run `command` with `-c`, with the
        /// environment `fake-ssh` gives one.
        fn login(&self, login: &[&str], command: &str) -> Command {
            let mut shell = Command::new(login[0]);
            shell
                .args(&login[1..])
                .arg("-c")
                .arg(command)
                .current_dir(self.home())
                .env_clear()
                .env("HOME", self.home())
                .env("SHELL", self.path("login-sh"))
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", self.path("bin").display()),
                )
                .env("LC_ALL", "C")
                .stdin(Stdio::null());
            shell
        }

        /// The standard output of a run of `login` that must have
        /// succeeded with nothing of a stand-in's complaints on its
        /// standard error.
        fn answer(
            &self,
            login: &[&str],
            status: std::process::ExitStatus,
            stdout: &[u8],
            stderr: &[u8],
        ) -> String {
            let stderr = String::from_utf8_lossy(stderr);
            let what = format!("{login:?} with sh as {}", self.shell);
            assert!(status.success(), "{what}: {status:?}: {stderr}");
            assert!(
                !stderr.contains("fake ps") && !stderr.contains("stand-in sh"),
                "{what}: {stderr}"
            );
            String::from_utf8(stdout.to_vec()).unwrap()
        }

        fn check(&self, home: &str) -> String {
            self.run(CHECK_SCRIPT, &[home])
        }

        fn start(&self, home: &str, listen: &str) -> String {
            self.run(START_SCRIPT, &[home, listen])
        }

        /// [`Machine::start`], and how long it took, with its standard
        /// output and error sent to files of the machine, not pipes: the
        /// time is the login shell's own. On macOS a new pipe gets its
        /// close-on-exec flag only after it is made, so a process another
        /// test starts in between can inherit its write end, and
        /// `Command::output` then waits for that process too. A file is
        /// opened with the flag set. Every stand-in the start runs (`sh`,
        /// `ps`, `timeout`, `busctl`, `systemd-run`, the login shell and the
        /// daemon of `~/.smithagents`) is run once first (see [`warm`]), so
        /// the time is not that of macOS's first look at them.
        fn timed_start(&self, home: &str, listen: &str) -> (String, std::time::Duration) {
            self.warm_bin(&["sh", "ps", "timeout", "busctl", "systemd-run"]);
            warm(&self.path("login-sh"));
            let daemon = self.daemon_home().join("bin").join("smithagentsd");
            if daemon.exists() {
                warm(&daemon);
            }
            let words = [
                ShellWord::new(home).unwrap(),
                ShellWord::new(listen).unwrap(),
            ];
            let command = remote_command(&START_SCRIPT, &words);
            let (stdout, stderr) = (self.path("start.out"), self.path("start.err"));
            let began = std::time::Instant::now();
            let status = self
                .login(&["/bin/sh"], &command)
                .stdout(std::fs::File::create(&stdout).unwrap())
                .stderr(std::fs::File::create(&stderr).unwrap())
                .status()
                .unwrap();
            let took = began.elapsed();
            let (stdout, stderr) = (
                std::fs::read(stdout).unwrap(),
                std::fs::read(stderr).unwrap(),
            );
            (self.answer(&["/bin/sh"], status, &stdout, &stderr), took)
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            // Every stand-in ends within a tenth of a second.
            let _ = std::fs::remove_file(self.path("hold"));
        }
    }

    fn quoted(text: impl AsRef<Path>) -> String {
        let text = text.as_ref().to_str().unwrap();
        assert!(!text.contains('\''), "{text}");
        format!("'{text}'")
    }

    /// `path` is a script of `body`. Its first line ends it at once when
    /// `STAND_IN_WARM_UP` is set (see [`warm`]); nothing the fake machine
    /// runs has that variable, since its environment is cleared.
    fn script(path: &Path, body: &str) {
        std::fs::write(
            path,
            format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n{body}\n"),
        )
        .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The script at `path` is run once, where nothing is timed, and ends
    /// at its first line. macOS checks a program the first time it runs:
    /// on the gate's machine the first run of a script just written took
    /// 0.15 s at the median and up to 2.5 s, and up to 4.6 s while these
    /// tests ran, against a few milliseconds for its second run. That is
    /// longer than the 3 s a question gets, so a stand-in that a 3 s
    /// `timeout` or a timed start runs is run once first
    /// ([`Machine::warm_questions`], [`Machine::timed_start`]).
    fn warm(path: &Path) {
        let warmed = Command::new(path)
            .env_clear()
            .env("STAND_IN_WARM_UP", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(warmed.success(), "{}: {warmed:?}", path.display());
    }

    /// A lockfile naming `pid`, as the daemon writes it: one line.
    fn lockfile_of(pid: u32) -> String {
        format!(
            "{{\"pid\":{pid},\"port\":50123,\"token\":\"s3cr3t\",\"version\":\"0.1.0\",\
             \"tls\":{{\"port\":7443,\"fingerprint\":\"sha256:{}\"}}}}",
            "ab".repeat(32)
        )
    }

    fn this_lockfile() -> DaemonInfo {
        serde_json::from_str(&lockfile_of(std::process::id())).unwrap()
    }

    /// Every file whose name starts with `pwned` under `dir`.
    fn pwned_files(dir: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                found.extend(pwned_files(&path));
            } else if entry.file_name().to_string_lossy().starts_with("pwned") {
                found.push(path.display().to_string());
            }
        }
        found
    }

    #[test]
    fn a_daemon_is_known_by_its_name_on_macos_and_on_linux() {
        let pid = std::process::id();
        let lock = lockfile_of(pid);
        for shell in shells() {
            let m = Machine::new(shell);
            m.lockfile(&m.daemon_home(), &lock);
            for ps in [Ps::MacOs, Ps::Linux] {
                let running = |started_as: &str| {
                    m.ps_says(pid, started_as, ps);
                    let out = m.check("~/.smithagents");
                    (parse_check(&out).unwrap().running, out)
                };
                for started_as in [
                    "/path/to/home/.smithagents/bin/smithagentsd",
                    "/path with spaces/bin/smithagentsd",
                    // Started by its name, found on PATH.
                    "smithagentsd",
                ] {
                    let (found, out) = running(started_as);
                    let what = format!("{shell} {ps:?} {started_as}");
                    assert_eq!(found, Some(this_lockfile()), "{what}");
                    assert!(
                        out.contains(&format!("running=1\nlock={lock}\n")),
                        "{what}: {out}"
                    );
                }
                for started_as in [
                    "/bin/sleep",
                    "sleep",
                    "/path/to/not-smithagentsd",
                    "/path/to/smithagentsd.old",
                    // Linux cuts these to `smithagentsd-v2` and `smithagentsdaem`.
                    "/path/to/smithagentsd-v2-nightly",
                    "/path/to/smithagentsdaemon",
                    // A pid that is gone by the time ps looks.
                    "",
                ] {
                    let (found, out) = running(started_as);
                    let what = format!("{shell} {ps:?} {started_as:?}");
                    assert_eq!(found, None, "{what}");
                    assert!(out.ends_with("running=0\n"), "{what}: {out}");
                    assert!(!out.contains("lock="), "{what}: {out}");
                }
            }
        }
    }

    #[test]
    fn a_lockfile_that_names_no_live_daemon_is_not_running() {
        let pid = std::process::id();
        for shell in shells() {
            let m = Machine::new(shell);
            m.this_process_is_the_daemon_of(&m.daemon_home());
            // Larger than a lockfile ever is: not read as one, whatever its
            // pid.
            let huge = format!("{}{}", lockfile_of(pid), " ".repeat(8192));
            for lock in [
                // A pid no process has (above every system's limit).
                lockfile_of(2_000_000_000),
                "{\"pid\":1,\"port\":1}".to_owned(),
                "{\"pid\":0,\"port\":1}".to_owned(),
                "{\"pid\":-1,\"port\":1}".to_owned(),
                format!("{{\"pid\":{pid}}}"),
                format!("{{\"pid\":{pid}x,\"port\":1}}"),
                format!("{{\"pid\":99999999999999999999999{pid},\"port\":1}}"),
                // ksh93 reads an operand of `-gt` as arithmetic, where a
                // subscript runs a command substitution: never evaluated.
                format!("{{\"pid\":a[$(touch pwned)]{pid},\"port\":1}}"),
                format!("{{\"pid\":{pid}+a[$(touch pwned2)],\"port\":1}}"),
                format!("{{\"pid\": {pid},\"port\":1}}"),
                "{\"port\":1}".to_owned(),
                "not json".to_owned(),
                String::new(),
                huge,
            ] {
                m.lockfile(&m.daemon_home(), &lock);
                let out = m.check("~/.smithagents");
                let what = format!("{shell} {:?}", &lock[..lock.len().min(60)]);
                assert_eq!(parse_check(&out).unwrap().running, None, "{what}");
                assert!(out.len() < 1024, "{what}: {} bytes", out.len());
            }
            assert_eq!(
                pwned_files(m.scratch.path()),
                Vec::<String>::new(),
                "{shell}"
            );
            // The same lockfile, not too long, is the daemon's.
            m.lockfile(&m.daemon_home(), &lockfile_of(pid));
            let out = m.check("~/.smithagents");
            assert_eq!(parse_check(&out).unwrap().running, Some(this_lockfile()));
        }
    }

    #[test]
    fn the_version_is_one_line_or_the_daemon_is_unusable() {
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            let daemon = |m: &Machine| {
                let out = m.check("~/.smithagents");
                assert!(
                    out.len() < 8192,
                    "{shell}: the check printed {} bytes",
                    out.len()
                );
                let line = out
                    .lines()
                    .find(|l| l.starts_with("daemon="))
                    .unwrap()
                    .to_owned();
                (parse_check(&out).unwrap().daemon, line)
            };
            assert_eq!(daemon(&m), (DaemonFound::Missing, "daemon=".to_owned()));
            m.program(&home, "echo \"smithagentsd 0.1.0 protocol 2\"");
            assert!(matches!(daemon(&m).0, DaemonFound::Found(_)), "{shell}");
            for body in [
                // Fails, with and without the line.
                "echo \"smithagentsd 0.1.0 protocol 2\"; exit 1",
                "exit 1",
                // Prints nothing.
                "exit 0",
                // Prints more than the version line, before or after it.
                "echo \"Welcome\"; echo \"smithagentsd 0.1.0 protocol 2\"",
                "echo \"smithagentsd 0.1.0 protocol 2\"; echo \"running=1\"",
                // An older daemon prints its usage.
                "echo \"usage: smithagentsd [--home <dir>]\"",
                // A file that prints a mebibyte: only a few KiB are read.
                "head -c 1048576 /dev/zero | tr \"\\0\" x",
                "head -c 1048576 /dev/zero | tr \"\\0\" x; exit 1",
                // A version line whose version is a mebibyte, or holds an
                // escape or a direction character, or is too long: a
                // version is 1 to 64 of 0-9 A-Z a-z . + -, nothing else is
                // shown or logged.
                "printf \"smithagentsd \"; head -c 1048576 /dev/zero | tr \"\\0\" 1; \
                 echo \" protocol 5\"",
                "printf \"smithagentsd 0.1.0\\033[31m protocol 5\\n\"",
                "printf \"smithagentsd 0.1.0\\342\\200\\256 protocol 5\\n\"",
                "echo \"smithagentsd 0.1.0+aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
                 protocol 5\"",
            ] {
                m.program(&home, body);
                let (found, line) = daemon(&m);
                assert_eq!(found, DaemonFound::Unusable, "{shell}: {body}");
                assert!(line.len() <= 4096 + "daemon=".len(), "{shell}: {body}");
            }
            // It is asked with --version alone.
            m.program(
                &home,
                "if [ \"$*\" = --version ]; then echo \"smithagentsd 0.1.0 protocol 2\"; fi",
            );
            assert!(matches!(daemon(&m).0, DaemonFound::Found(_)), "{shell}");
        }
    }

    #[test]
    fn homes_with_shell_characters_arrive_as_one_literal_folder() {
        for shell in shells() {
            let m = Machine::new(shell);
            let remote = m.home().to_str().unwrap().to_owned();
            let absolute = format!("{remote}/abs $(touch pwned4) dir");
            for typed in [
                "~/sa $(touch pwned) `touch pwned2`",
                "~/a b/$HOME/*",
                "~/-x $(touch pwned3)",
                "~/d\u{e9} j\u{e0}/\u{65e5}\u{672c} \"q\" %s %n=x;y|z&w",
                &absolute,
            ] {
                let expected = match typed.strip_prefix("~/") {
                    Some(rest) => format!("{remote}/{rest}"),
                    None => typed.to_owned(),
                };
                let r = parse_check(&m.check(typed)).unwrap();
                assert_eq!(r.home, expected, "{shell} {typed}");
                assert_eq!(
                    (r.daemon, r.running),
                    (DaemonFound::Missing, None),
                    "{shell} {typed}"
                );
            }
            // Found, started and found running there.
            let typed = "~/-sa $(touch pwned) `touch pwned2` $HOME * d\u{e9}";
            let home = PathBuf::from(format!("{remote}/{}", &typed[2..]));
            m.stand_in(&home);
            m.this_process_is_the_daemon_of(&home);
            assert!(matches!(
                parse_check(&m.check(typed)).unwrap().daemon,
                DaemonFound::Found(_)
            ));
            let out = m.start(typed, "127.0.0.1:0");
            assert_eq!(parse_start(&out, Some(0)), Ok(this_lockfile()), "{shell}");
            assert_eq!(
                m.started_args(&home),
                [
                    "--home",
                    home.to_str().unwrap(),
                    "--no-idle-exit",
                    "--listen",
                    "127.0.0.1:0"
                ],
                "{shell}"
            );
            let r = parse_check(&m.check(typed)).unwrap();
            assert_eq!(r.running, Some(this_lockfile()), "{shell}");
            assert_eq!(
                pwned_files(m.scratch.path()),
                Vec::<String>::new(),
                "{shell}"
            );
        }
    }

    #[test]
    fn a_daemon_already_running_is_answered_without_starting_another() {
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            m.stand_in(&home);
            m.this_process_is_the_daemon_of(&home);
            let out = m.start("~/.smithagents", "");
            assert_eq!(parse_start(&out, None), Ok(this_lockfile()), "{shell}");
            assert_eq!(m.launches(&home), 1, "{shell}");
            assert_eq!(
                m.started_args(&home),
                ["--home", home.to_str().unwrap(), "--no-idle-exit"]
            );
            // Its log grew past 10 MiB: a second start moves nothing, and
            // launches nothing.
            let log = home.join("run").join("daemon.log");
            std::fs::File::options()
                .write(true)
                .open(&log)
                .unwrap()
                .set_len(10 * 1024 * 1024 + 1)
                .unwrap();
            let again = m.start("~/.smithagents", "");
            assert_eq!(again, out, "{shell}");
            assert_eq!(m.launches(&home), 1, "{shell}");
            assert!(!home.join("run").join("daemon.log.1").exists(), "{shell}");
            assert_eq!(std::fs::metadata(&log).unwrap().len(), 10 * 1024 * 1024 + 1);
        }
    }

    #[test]
    fn a_second_daemon_that_finds_the_home_taken_waits_for_the_first() {
        let pid = std::process::id();
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            m.this_process_is_the_daemon_of(&home);
            // The daemon exits 3 at once, as one does when another holds the
            // home; that other one writes its lockfile a moment later.
            let lock_path = home.join("run").join("daemon.json");
            m.program(
                &home,
                &format!(
                    "(/bin/sleep 1; printf \"%s\" {} > {}) </dev/null >/dev/null 2>&1 &\nexit 3",
                    quoted(lockfile_of(pid)),
                    quoted(&lock_path)
                ),
            );
            let out = m.start("~/.smithagents", "");
            assert_eq!(parse_start(&out, None), Ok(this_lockfile()), "{shell}");
        }
    }

    #[test]
    fn a_daemon_that_ends_says_how_with_its_log() {
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            let ended = |m: &Machine| match parse_start(&m.start("~/.smithagents", ""), None) {
                Err(RemoteError::DidNotStart { exit, log }) => (exit, log),
                other => panic!("{shell}: not DidNotStart: {other:?}"),
            };
            if !watches_its_job(shell) {
                // Its end is not watched: still starting once the wait
                // (made to take no time) has passed, never a "did not start".
                m.instant_sleep();
                m.program(&home, "exit 7");
                assert_eq!(ended(&m).0, None, "{shell}");
                continue;
            }
            m.program(&home, "echo first; echo boom >&2; exit 7");
            let (exit, log) = ended(&m);
            assert_eq!(exit, Some(7), "{shell}");
            assert_eq!(log.last().map(String::as_str), Some("boom"), "{shell}");
            // A program that cannot be run there: nohup says why.
            std::fs::set_permissions(
                home.join("bin").join("smithagentsd"),
                std::fs::Permissions::from_mode(0o644),
            )
            .unwrap();
            let (exit, log) = ended(&m);
            assert_eq!(exit, Some(126), "{shell}: {log:?}");
            assert!(
                log.last().is_some_and(|l| l.contains("nohup")),
                "{shell}: {log:?}"
            );
            std::fs::remove_file(home.join("bin").join("smithagentsd")).unwrap();
            let (exit, log) = ended(&m);
            assert_eq!(exit, Some(127), "{shell}: {log:?}");
            assert!(
                log.last().is_some_and(|l| l.contains("nohup")),
                "{shell}: {log:?}"
            );
        }
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_an_end_with_its_reason() {
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            m.stand_in(&home);
            // `run` is a file: mkdir fails, and waiting would not change it.
            std::fs::write(home.join("run"), "").unwrap();
            let out = m.start("~/.smithagents", "");
            let Err(RemoteError::DidNotStart { exit, log }) = parse_start(&out, None) else {
                panic!("{shell}: not DidNotStart: {out}");
            };
            assert!(exit.is_some_and(|code| code != 0), "{shell}: {exit:?}");
            let last = log.last().unwrap();
            assert!(
                last.starts_with("mkdir:") && last.contains(home.to_str().unwrap()),
                "{shell}: {last}"
            );
            assert_eq!(m.launches(&home), 0, "{shell}");
        }
    }

    #[test]
    fn a_daemon_that_writes_no_lockfile_in_ten_seconds_is_still_starting() {
        for shell in shells().into_iter().filter(|s| sleeps_with_the_fake(s)) {
            for (sleep, ticks) in [
                // A `sleep` that takes a fraction: 50 of 0.2 s.
                ("echo \"$1\" >> {slept}; exit 0", vec!["0.2"; 50]),
                // One that does not: each refused 0.2 s, then 1 s, 10 times.
                (
                    "echo \"$1\" >> {slept}; [ \"$1\" = 1 ]",
                    ["0.2", "1"].repeat(10),
                ),
            ] {
                let m = Machine::new(shell);
                let home = m.daemon_home();
                let slept = m.path("slept");
                m.fake_sleep(&sleep.replace("{slept}", &quoted(&slept)));
                // Alive, and no lockfile. (With a `sleep` that takes no
                // time it may not have printed anything yet.)
                m.program(&home, &m.stay());
                let out = m.start("~/.smithagents", "");
                assert!(
                    matches!(
                        parse_start(&out, None),
                        Err(RemoteError::DidNotStart { exit: None, .. })
                    ),
                    "{shell}: {out}"
                );
                let slept = std::fs::read_to_string(&slept)
                    .unwrap_or_else(|e| panic!("{shell}: its sleep was not the fake one: {e}"));
                assert_eq!(slept.lines().collect::<Vec<_>>(), ticks, "{shell}");
            }
        }
    }

    #[test]
    fn a_log_over_ten_mebibytes_is_moved_aside() {
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            m.this_process_is_the_daemon_of(&home);
            let run = home.join("run");
            let lock_path = run.join("daemon.json");
            // It writes to its log, then a lockfile naming this test's
            // process: the start answers once it has written to its log.
            m.program(
                &home,
                &format!(
                    "echo boom\nprintf \"%s\" {} > {}",
                    quoted(lockfile_of(std::process::id())),
                    quoted(&lock_path)
                ),
            );
            std::fs::create_dir_all(&run).unwrap();
            let (log, moved) = (run.join("daemon.log"), run.join("daemon.log.1"));
            let len = |path: &Path| std::fs::metadata(path).unwrap().len();
            // Exactly 10 MiB (a file with nothing written in it) stays.
            std::fs::File::create(&log)
                .unwrap()
                .set_len(10 * 1024 * 1024)
                .unwrap();
            assert_eq!(
                parse_start(&m.start("~/.smithagents", ""), None),
                Ok(this_lockfile()),
                "{shell}"
            );
            assert!(!moved.exists(), "{shell}");
            let grown = len(&log);
            assert!(grown > 10 * 1024 * 1024, "{shell}");
            // Over it, it is moved aside before the daemon starts.
            std::fs::remove_file(&lock_path).unwrap();
            assert_eq!(
                parse_start(&m.start("~/.smithagents", ""), None),
                Ok(this_lockfile()),
                "{shell}"
            );
            assert_eq!(len(&moved), grown, "{shell}");
            assert!(len(&log) < 1024, "{shell}: {}", len(&log));
            let mode = std::fs::metadata(&run).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{shell}");
        }
    }

    #[test]
    fn the_daemon_gets_the_login_shells_path_and_nothing_else_it_prints() {
        let profile_path = "/path/to/profile/bin:/usr/bin:/bin";
        // A login shell whose profile prints before what it runs, and sets
        // PATH.
        let profile = |prints: &str| {
            format!(
                "{prints}\n\
                 if [ \"$1\" = -lc ]; then shift; PATH={profile_path}; export PATH; \
                 exec /bin/sh -c \"$@\"; fi\n\
                 exec /bin/sh \"$@\""
            )
        };
        for shell in shells() {
            for (login, expected) in [
                (
                    profile(
                        "echo \"Welcome to the box\"\necho \"smithagents_path=/not/this/one\"\n\
                         echo \"noise\" >&2",
                    ),
                    profile_path.to_owned(),
                ),
                // Text without a line break of its own before the marker.
                (profile("printf \"no line break\""), profile_path.to_owned()),
                // A profile that fails: the script's own PATH.
                (
                    "echo \"the profile cannot be read\" >&2\nexit 1".to_owned(),
                    format!("{}:/usr/bin:/bin", "BIN"),
                ),
            ] {
                let m = Machine::new(shell);
                let home = m.daemon_home();
                let expected = expected.replace("BIN", m.path("bin").to_str().unwrap());
                m.login_shell(&login);
                m.stand_in(&home);
                m.this_process_is_the_daemon_of(&home);
                let out = m.start("~/.smithagents", "");
                assert!(out.starts_with("started=1\n"), "{shell}: {out}");
                assert_eq!(m.started_path(&home), expected, "{shell}: {login}");
            }
        }
    }

    /// Where logind says this user lingers and `systemd-run --user --scope`
    /// works, the daemon is started in a scope of the user's own service
    /// manager, which outlives the session: a probe that runs `true` first,
    /// then the daemon's command line as built after `systemd-run --user
    /// --scope --quiet --`, with the login shell's `PATH`. The daemon runs
    /// in the process `systemd-run` exec'd into (the probe writes
    /// `systemd-run.pid` first, the launch then writes it again), and the
    /// answer is the same bytes as a start inside the session. `timeout -k
    /// 1 3` is tried on `true` first, then asks both questions, and runs
    /// nothing else.
    #[test]
    fn the_daemon_is_started_outside_the_session_where_the_user_lingers() {
        let profile_path = "/path/to/profile/bin:/usr/bin:/bin";
        for shell in shells() {
            for (listen, more) in [("", ""), ("127.0.0.1:0", " --listen 127.0.0.1:0")] {
                let m = Machine::new(shell);
                let home = m.daemon_home();
                m.login_shell(&format!(
                    "if [ \"$1\" = -lc ]; then shift; PATH={profile_path}; export PATH; \
                     exec /bin/sh -c \"$@\"; fi\n\
                     exec /bin/sh \"$@\""
                ));
                m.stand_in(&home);
                m.this_process_is_the_daemon_of(&home);
                m.systemd(Some(true), true);
                let out = m.start("~/.smithagents", listen);
                let what = format!("{shell} {listen:?}");
                assert_eq!(
                    out,
                    format!("started=1\nlock={}\n", lockfile_of(std::process::id())),
                    "{what}"
                );
                let home_text = home.to_str().unwrap();
                assert_eq!(
                    m.calls("systemd-run"),
                    [
                        "--user --scope --quiet -- true".to_owned(),
                        format!(
                            "--user --scope --quiet -- nohup {home_text}/bin/smithagentsd \
                             --home {home_text} --no-idle-exit{more}"
                        ),
                    ],
                    "{what}"
                );
                let systemd_run = m.path("bin").join("systemd-run");
                assert_eq!(
                    m.calls("timeout"),
                    [
                        "-k 1 3 true".to_owned(),
                        format!("-k 1 3 busctl {}", m.linger_question()),
                        format!(
                            "-k 1 3 {} --user --scope --quiet -- true",
                            systemd_run.display()
                        ),
                    ],
                    "{what}"
                );
                assert_eq!(m.calls("busctl"), [m.linger_question()], "{what}");
                assert_eq!(m.systemd_run_pid(), Some(m.started_pid(&home)), "{what}");
                let mut args = vec!["--home", home_text, "--no-idle-exit"];
                if !listen.is_empty() {
                    args.extend(["--listen", listen]);
                }
                assert_eq!(m.started_args(&home), args, "{what}");
                assert_eq!(m.started_path(&home), profile_path, "{what}");
                assert_eq!(m.launches(&home), 1, "{what}");
            }
        }
    }

    /// Anywhere else the daemon is started inside the session, by the same
    /// command line as before: no lingering, no answer from logind (no
    /// `busctl`, or one that fails or prints anything but `b true`), no
    /// `systemd-run`, or one whose probe fails. Only that last asks
    /// `systemd-run` anything, and only the probe; the daemon runs in no
    /// process `systemd-run` ran, with the arguments of plan 2's start, and
    /// the answer is the same bytes.
    #[test]
    fn without_lingering_or_a_user_manager_it_starts_as_before() {
        let busctl_prints = |text: &'static str| {
            move |m: &Machine| {
                m.systemd(Some(true), true);
                m.stand_in_program("busctl", &format!("printf \"%s\" {}", quoted(text)));
            }
        };
        type Setup = Box<dyn Fn(&Machine) + Sync>;
        let machines: Vec<(&str, Setup, bool)> = vec![
            ("no systemd", Box::new(|_: &Machine| {}), false),
            (
                "no lingering",
                Box::new(|m: &Machine| m.systemd(Some(false), true)),
                false,
            ),
            (
                "no answer from logind",
                Box::new(|m: &Machine| m.systemd(None, true)),
                false,
            ),
            (
                "a probe that fails",
                Box::new(|m: &Machine| m.systemd(Some(true), false)),
                true,
            ),
            (
                "lingering and no systemd-run",
                Box::new(|m: &Machine| {
                    m.systemd(Some(true), true);
                    std::fs::remove_file(m.path("bin").join("systemd-run")).unwrap();
                }),
                false,
            ),
            // Only the whole answer `b true` is lingering.
            (
                "b true twice",
                Box::new(busctl_prints("b true\nb true\n")),
                false,
            ),
            (
                "b true and more",
                Box::new(busctl_prints("b true x\n")),
                false,
            ),
        ];
        // The shells run side by side: each start mostly waits.
        let machines = &machines;
        std::thread::scope(|threads| {
            for shell in shells() {
                threads.spawn(move || {
                    for (name, setup, probed) in machines {
                        let m = Machine::new(shell);
                        let home = m.daemon_home();
                        m.stand_in(&home);
                        m.this_process_is_the_daemon_of(&home);
                        setup(&m);
                        let out = m.start("~/.smithagents", "127.0.0.1:0");
                        let what = format!("{shell} {name}");
                        assert_eq!(
                            out,
                            format!("started=1\nlock={}\n", lockfile_of(std::process::id())),
                            "{what}"
                        );
                        // The stand-in busctl is asked wherever there is a
                        // stand-in timeout.
                        let asked = *name != "no systemd";
                        assert_eq!(m.calls("busctl").len(), usize::from(asked), "{what}");
                        let probe = ["--user --scope --quiet -- true"];
                        assert_eq!(
                            m.calls("systemd-run"),
                            probe[..usize::from(*probed)],
                            "{what}"
                        );
                        assert_eq!(m.systemd_run_pid(), None, "{what}");
                        assert_eq!(m.started_args(&home), plan_2_arguments(&home), "{what}");
                        assert_eq!(m.launches(&home), 1, "{what}");
                    }
                });
            }
        });
    }

    /// The arguments plan 2's start gives the daemon of `home` with
    /// `127.0.0.1:0` to listen on.
    fn plan_2_arguments(home: &Path) -> [&str; 5] {
        [
            "--home",
            home.to_str().unwrap(),
            "--no-idle-exit",
            "--listen",
            "127.0.0.1:0",
        ]
    }

    /// Each question is asked through `timeout -k 1 3`, and one that does
    /// not answer in time is "no": a `busctl` that never answers (and only
    /// SIGKILL ends), a probe that never ends (SIGTERM ends it). A machine
    /// with no usable `timeout` (none, or one that refuses `-k`) is asked
    /// neither question. In each the daemon is started inside the session
    /// as before, with the same answer and the same arguments, within the
    /// two limits and a margin, and the process that hung is gone. The
    /// shells run side by side: the hangs are mostly waiting.
    #[test]
    fn a_question_that_hangs_or_no_usable_timeout_starts_the_daemon_as_before() {
        type Setup = fn(&Machine);
        let machines: [(&str, Setup, bool); 4] = [
            ("busctl hangs", Machine::busctl_hangs, true),
            ("the probe hangs", Machine::probe_hangs, true),
            ("no timeout", Machine::no_timeout, false),
            (
                "a timeout that refuses -k",
                Machine::timeout_refuses_k,
                false,
            ),
        ];
        // The two limits, 3 s and a kill 1 s later, and a margin for a
        // busy machine: far less than the start's own 30 s.
        let limit = std::time::Duration::from_secs(4 + 8);
        let probe = "--user --scope --quiet -- true";
        // Taking the stand-in away leaves the fake machine without a
        // `timeout` only where the system folders on its `PATH` have none.
        let own_timeout = system_timeout();
        if let Some(own) = own_timeout {
            eprintln!("skipped \"no timeout\": this machine has {own} on the fake machine's PATH");
        }
        std::thread::scope(|threads| {
            for shell in shells() {
                threads.spawn(move || {
                    for (name, setup, hangs) in machines {
                        if name == "no timeout" && own_timeout.is_some() {
                            continue;
                        }
                        let m = Machine::new(shell);
                        let home = m.daemon_home();
                        m.stand_in(&home);
                        m.this_process_is_the_daemon_of(&home);
                        m.systemd(Some(true), true);
                        setup(&m);
                        let (out, took) = m.timed_start("~/.smithagents", "127.0.0.1:0");
                        let what = format!("{shell} {name}");
                        assert_eq!(
                            out,
                            format!("started=1\nlock={}\n", lockfile_of(std::process::id())),
                            "{what}"
                        );
                        assert!(took < limit, "{what}: {took:?}");
                        let check = "-k 1 3 true".to_owned();
                        let question = format!("-k 1 3 busctl {}", m.linger_question());
                        let probed = format!(
                            "-k 1 3 {} {probe}",
                            m.path("bin").join("systemd-run").display()
                        );
                        let (timeout, systemd_run) = match name {
                            "busctl hangs" => (vec![check, question], Vec::new()),
                            "the probe hangs" => (vec![check, question, probed], vec![probe]),
                            "no timeout" => (Vec::new(), Vec::new()),
                            // Only the check of timeout itself.
                            _ => (vec![check], Vec::new()),
                        };
                        assert_eq!(m.calls("timeout"), timeout, "{what}");
                        let asked = usize::from(hangs);
                        assert_eq!(m.calls("busctl").len(), asked, "{what}");
                        assert_eq!(m.calls("systemd-run"), systemd_run, "{what}");
                        assert_eq!(m.systemd_run_pid(), None, "{what}");
                        assert_eq!(m.started_args(&home), plan_2_arguments(&home), "{what}");
                        assert_eq!(m.launches(&home), 1, "{what}");
                        if hangs {
                            // It really waited, and the process that hung
                            // was ended by the timeout, not left behind.
                            let least = std::time::Duration::from_secs(3);
                            assert!(took >= least, "{what}: {took:?}");
                            assert!(m.path("timeout.pids").exists(), "{what}");
                        }
                        // Neither the hung process nor the stand-in timeout,
                        // its watcher or their sleeps outlived the start.
                        assert_eq!(m.left_running(), Vec::<String>::new(), "{what}");
                    }
                });
            }
        });
    }

    /// The login shells installed here, each without its startup files.
    /// sshd hands the command to the owner's login shell, which reads it
    /// first: csh and tcsh read `!` as a history event even inside single
    /// quotes.
    fn login_shells() -> Vec<Vec<&'static str>> {
        let logins: Vec<Vec<&str>> = [
            vec!["/bin/sh"],
            vec!["/bin/bash"],
            vec!["/bin/dash"],
            vec!["/bin/ksh"],
            vec!["/bin/zsh", "-f"],
            vec!["/bin/tcsh", "-f"],
            vec!["/bin/csh", "-f"],
        ]
        .into_iter()
        .filter(|login| Path::new(login[0]).exists())
        .collect();
        assert!(logins.iter().any(|l| l[0] == "/bin/sh"));
        logins
    }

    #[test]
    fn the_scripts_arrive_whole_through_every_login_shell() {
        let logins = login_shells();
        for shell in shells() {
            let m = Machine::new(shell);
            let typed = "~/sa $(touch pwned) `touch pwned2` $HOME";
            let home = PathBuf::from(format!("{}/{}", m.home().display(), &typed[2..]));
            m.stand_in(&home);
            m.this_process_is_the_daemon_of(&home);
            let lockfile = home.join("run").join("daemon.json");
            for login in &logins {
                let what = format!("{login:?} with sh as {shell}");
                // A start that starts one, each time.
                let _ = std::fs::remove_file(&lockfile);
                let out = m.run_in(login, START_SCRIPT, &[typed, ""]);
                assert_eq!(
                    parse_start(&out, None),
                    Ok(this_lockfile()),
                    "{what}: {out}"
                );
                let r = parse_check(&m.run_in(login, CHECK_SCRIPT, &[typed]));
                let r = r.unwrap_or_else(|e| panic!("{what}: {e:?}"));
                assert_eq!(r.home, home.to_str().unwrap(), "{what}");
                assert!(matches!(r.daemon, DaemonFound::Found(_)), "{what}");
                assert_eq!(r.running, Some(this_lockfile()), "{what}");
            }
            assert_eq!(m.launches(&home), logins.len(), "{shell}");
            assert_eq!(
                pwned_files(m.scratch.path()),
                Vec::<String>::new(),
                "{shell}"
            );
        }
    }

    /// A start through the user's own service manager, where the user
    /// lingers, arrives whole through every login shell too.
    #[test]
    fn the_scope_launch_arrives_whole_through_every_login_shell() {
        let logins = login_shells();
        for shell in shells() {
            let m = Machine::new(shell);
            let typed = "~/sa $(touch pwned) `touch pwned2` $HOME";
            let home = PathBuf::from(format!("{}/{}", m.home().display(), &typed[2..]));
            m.stand_in(&home);
            m.this_process_is_the_daemon_of(&home);
            let lockfile = home.join("run").join("daemon.json");
            m.systemd(Some(true), true);
            for login in &logins {
                let what = format!("{login:?} with sh as {shell}, lingering");
                let _ = std::fs::remove_file(&lockfile);
                let out = m.run_in(login, START_SCRIPT, &[typed, ""]);
                assert_eq!(
                    parse_start(&out, None),
                    Ok(this_lockfile()),
                    "{what}: {out}"
                );
                assert_eq!(m.systemd_run_pid(), Some(m.started_pid(&home)), "{what}");
                assert_eq!(
                    m.started_args(&home),
                    ["--home", home.to_str().unwrap(), "--no-idle-exit"],
                    "{what}"
                );
            }
            assert_eq!(m.launches(&home), logins.len(), "{shell}");
            assert_eq!(m.calls("systemd-run").len(), 2 * logins.len(), "{shell}");
            assert_eq!(
                pwned_files(m.scratch.path()),
                Vec::<String>::new(),
                "{shell}"
            );
        }
    }

    /// zsh as `/bin/sh` prints a job line for `jobs -p`, another shell
    /// might print nothing: neither is taken for the daemon's pid. A daemon
    /// that starts is found by its lockfile; one that ends at once is still
    /// starting after the wait, never a false "did not start".
    #[test]
    fn a_shell_whose_jobs_gives_no_plain_pid_still_starts_the_daemon() {
        for jobs in ["[1]  + 4242 running    nohup /path/to/smithagentsd\n", ""] {
            let m = Machine::new("/bin/sh");
            m.jobs_prints(jobs);
            let home = m.daemon_home();
            m.stand_in(&home);
            m.this_process_is_the_daemon_of(&home);
            let out = m.start("~/.smithagents", "");
            assert_eq!(
                parse_start(&out, None),
                Ok(this_lockfile()),
                "{jobs:?}: {out}"
            );
            assert_eq!(m.launches(&home), 1, "{jobs:?}");

            // A daemon that ends at once, with the wait made to take no time.
            let m = Machine::new("/bin/sh");
            m.jobs_prints(jobs);
            m.instant_sleep();
            m.program(&m.daemon_home(), "exit 7");
            let out = m.start("~/.smithagents", "");
            assert!(
                matches!(
                    parse_start(&out, None),
                    Err(RemoteError::DidNotStart { exit: None, .. })
                ),
                "{jobs:?}: {out}"
            );
        }
    }

    /// busybox's `ps` refuses `-p`. Where `/proc` cannot be read either
    /// (only this machine's case: a busybox machine has `/proc`), a running
    /// daemon is not recognised, and the answers stay the safe ones: the
    /// check says it is not running, and the start launches the daemon (a
    /// real one exits 3 while another holds its home) and says it is still
    /// starting. No lockfile is taken.
    #[test]
    fn where_ps_refuses_its_pid_option_and_there_is_no_proc_nothing_is_taken_for_the_daemon() {
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            m.stand_in(&home);
            m.ps_refuses_p();
            m.lockfile(&home, &lockfile_of(std::process::id()));
            let out = m.check("~/.smithagents");
            assert_eq!(parse_check(&out).unwrap().running, None, "{shell}");
            assert!(!out.contains("lock="), "{shell}: {out}");
            if !sleeps_with_the_fake(shell) {
                continue;
            }
            m.instant_sleep();
            let out = m.start("~/.smithagents", "");
            assert!(
                matches!(
                    parse_start(&out, None),
                    Err(RemoteError::DidNotStart { exit: None, .. })
                ),
                "{shell}: {out}"
            );
            assert!(!out.contains("lock="), "{shell}: {out}");
        }
    }

    /// Where `/proc/<pid>/comm` can be read (Linux, busybox's included), the
    /// name comes from it, with no `ps`. This machine has no `/proc`: the
    /// scripts are run with theirs replaced by a folder of the fake machine,
    /// and `ps` refuses `-p` as busybox's does.
    #[test]
    fn a_name_is_read_from_proc_where_there_is_one() {
        let pid = std::process::id();
        for shell in shells() {
            let m = Machine::new(shell);
            let home = m.daemon_home();
            m.ps_refuses_p();
            let proc = m.path("proc");
            let at = |text: &str, uses: usize| {
                let from = "\"/proc/";
                assert_eq!(
                    text.matches(from).count(),
                    uses,
                    "the scripts read /proc so"
                );
                text.replace(from, &format!("\"{}/", proc.display()))
            };
            let check = at(CHECK_SCRIPT.as_str(), 2);
            let start = at(START_SCRIPT.as_str(), 4);
            let comm = proc.join(pid.to_string()).join("comm");
            std::fs::create_dir_all(comm.parent().unwrap()).unwrap();
            m.lockfile(&home, &lockfile_of(pid));
            for (name, running) in [
                ("smithagentsd\n", true),
                // Linux keeps 15 characters of a name.
                ("smithagentsdaem\n", false),
                ("sleep\n", false),
                ("", false),
            ] {
                std::fs::write(&comm, name).unwrap();
                let out = m.run_text(&check, &["~/.smithagents"]);
                let found = parse_check(&out).unwrap().running;
                assert_eq!(found.is_some(), running, "{shell} {name:?}: {out}");
            }
            // No comm file for that pid: ps is asked, and refuses.
            std::fs::remove_file(&comm).unwrap();
            let out = m.run_text(&check, &["~/.smithagents"]);
            assert_eq!(parse_check(&out).unwrap().running, None, "{shell}");

            // The start finds the daemon it started the same way.
            std::fs::write(&comm, "smithagentsd\n").unwrap();
            std::fs::remove_file(home.join("run").join("daemon.json")).unwrap();
            m.stand_in(&home);
            let out = m.run_text(&start, &["~/.smithagents", ""]);
            assert_eq!(
                parse_start(&out, None),
                Ok(this_lockfile()),
                "{shell}: {out}"
            );
            assert_eq!(m.launches(&home), 1, "{shell}");
        }
    }
}
