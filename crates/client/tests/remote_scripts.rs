#![cfg(unix)]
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
//! machine has none of them. So are `perl`, `df` and the five tools
//! where a test of "Check the machine" says so
//! ([`Machine::perl_stand_in`], [`Machine::df_answers`],
//! [`Machine::tools`]): this machine has a `perl`, a `df` and, often, a
//! `git` of its own in the system folders, and a test of the tools puts
//! a stand-in of each tool first. On a Linux machine with systemd where
//! the test user lingers, a start with no stand-ins would ask that machine's
//! real `busctl` (a read) through its real `timeout`, and its real
//! `systemd-run --user` probe would fail: the fake machine's environment
//! is cleared, so there is no `XDG_RUNTIME_DIR` (nor
//! `DBUS_SESSION_BUS_ADDRESS`) to reach the user's own bus by. The start
//! then goes on as before, which is harmless.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use smithagents_core::daemon::DaemonInfo;
use smithagents_test_support::warm;

use smithagents_client::remote::{
    copy_unpack_command, extract_framed, install_stops, new_nonce, parse_activate, parse_check,
    parse_copy, parse_log, parse_machine, parse_start, parse_tools, quote, write_tar, BinFolder,
    BinOthers, Bundle, BundleRoots, DaemonFound, InstallKind, Machine as ParsedMachine,
    MachineCheck, RemoteError, Script, ShellWord, Tool, Tools, ACTIVATE_SCRIPT, CHECK_SCRIPT,
    COPY_SCRIPT, FINDER_FIXED_DIRS, LOG_SCRIPT, MACHINE_SCRIPT, OWN_CONNECTION_SCRIPT,
    START_SCRIPT, STOP_SCRIPT, TOOLS_SCRIPT,
};

const PERL_WATCH: &str = "@n = splice @ARGV, 0, 1; pipe RD, WR; pipe OK, GO; @w = fork; exit 126 if grep { not defined } @w; if (@w[0]) { close WR; close OK; @x = <RD>; close RD; setpgrp; print GO 1; close GO; exec @ARGV; exit 127 } @t = getppid; close RD; close WR; close GO; @g = <OK>; close OK; exit unless @g; close STDIN; close STDOUT; close STDERR; for (1 .. 10 * @n[0]) { exit unless getppid == @t[0]; select undef, undef, undef, 0.1 } exit unless getppid == @t[0]; kill -15, @t; for (1 .. 10) { exit unless kill 0, -@t[0]; select undef, undef, undef, 0.1 } kill -9, @t";

fn stdin_command(args: &[ShellWord]) -> String {
    let mut command = String::from("sh -s --");
    for arg in args {
        command.push(' ');
        command.push_str(&quote(arg.as_str()).unwrap());
    }
    command
}

fn copy_command(args: &[ShellWord]) -> String {
    let mut command = format!(
        "sh -c {} smithagents",
        quote(copy_unpack_command()).unwrap()
    );
    for arg in args {
        command.push(' ');
        command.push_str(&quote(arg.as_str()).unwrap());
    }
    command
}

fn unwrap_framed(raw: &str, nonce: &str) -> String {
    let lines = extract_framed(raw, nonce)
        .unwrap_or_else(|e| panic!("missing sentinel frame ({e}) in:\n{raw}"));
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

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
fn watches_its_job(_shell: &str) -> bool {
    true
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
    /// The stand-ins of `bin` [`Machine::warm_bin`] ran once already,
    /// each by its file's inode and modification time: one written
    /// again is a new file to macOS, and is run once again.
    warmed: std::sync::Mutex<std::collections::HashSet<(u64, i64, i64)>>,
}

impl Machine {
    fn new(shell: &'static str) -> Self {
        let m = Self {
            scratch: tempfile::tempdir().unwrap(),
            shell,
            warmed: std::sync::Mutex::default(),
        };
        std::fs::create_dir_all(m.home()).unwrap();
        std::fs::create_dir_all(m.path("bin")).unwrap();
        std::fs::write(m.path("hold"), "").unwrap();
        script(&m.path("bin").join("sh"), &format!("exec {shell} \"$@\""));
        // A login shell that reads no profile, as fake-ssh's.
        m.login_shell("if [ \"$1\" = -lc ]; then shift; set -- -c \"$@\"; fi\nexec /bin/sh \"$@\"");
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
    /// exit 1, as for a pid that is gone. `ps -p <pid> -o stat=` is this
    /// machine's own answer ([`PS_STAT`]). Any other arguments fail.
    fn ps_says(&self, pid: u32, started_as: &str, ps: Ps) {
        std::fs::write(self.path("started-as"), started_as).unwrap();
        let answer = match ps {
            Ps::MacOs => "printf \"%s\\n\" \"$s\"",
            Ps::Linux => "n=${s##*/}; printf \"%.15s\\n\" \"$n\"",
        };
        script(
            &self.path("bin").join("ps"),
            &format!(
                "{PS_STAT}\n\
                 [ \"$1\" = -p ] && [ \"$3\" = -o ] && [ \"$4\" = comm= ] && [ $# = 4 ] \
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
                "helpers='jobs() {{ cat {ans}; }}; '\n\
                 if [ \"$1\" = -c ]; then\n\
                   s=\"$2\"; shift 2\n\
                   exec {sh} -c \"$helpers$s\" \"$@\"\n\
                 elif [ \"$1\" = -s ]; then\n\
                   shift\n\
                   {{ printf '%s\\n' \"$helpers\"; cat; }} | exec {sh} -s \"$@\"\n\
                 else\n\
                   echo \"stand-in sh: $*\" >&2; exit 2\n\
                 fi",
                sh = self.shell,
                ans = quoted(&answer),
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

    /// `name` on the fake machine's `PATH`: a bound of the command it
    /// is given, as `timeout -k 1 <t>` runs one. `usage` checks the
    /// arguments, sets `t` to the seconds and leaves the command in
    /// `"$@"`. When the command is still there after `t` s, it gets
    /// SIGTERM, and SIGKILL 1 s later if it is still there; `ends` says
    /// whether those reach the command's process alone (busybox's
    /// `timeout`, and coreutils' run with `--foreground`) or its whole
    /// process group (coreutils' `timeout`, and the tools' `perl`
    /// watch). It exits the command's status, or, with
    /// `as_timeout`, 124 when the time ran out (137 when SIGKILL ended
    /// it), as `timeout` does.
    ///
    /// This machine may have no `timeout` to exec, so the stand-in does
    /// the wait itself: a watcher sleeps the real `t` s, then 1 s, and
    /// signals the command. It runs under bash, whose `set -m` gives
    /// each job a process group of its own without a terminal (dash's
    /// cannot): the command's group is what `ends` reaches, and the
    /// watcher's is how it is ended, sleep and all, once the command
    /// has ended, so no sleep of it is ever left behind. That group is
    /// sent SIGKILL twice, before and after the watcher is reaped: a
    /// sleep the watcher is forking when the first lands escapes it
    /// (macOS does not hold a fork back for a signal to its group;
    /// measured: 53 of 100 runs of `true` left one), but it is in the
    /// group by the second, and it starts nothing itself. Its own pid,
    /// its watcher's and each sleep's (each sleep writes its own) go to
    /// `<name>.pids`, one a line, so a test can see that none of them
    /// outlived the run ([`Machine::left_running`]). The tests time
    /// each run and look for the hung process afterwards, so the bound
    /// they see is a real one.
    fn bound_stand_in(&self, name: &str, usage: &str, ends: Ends, as_timeout: bool) {
        assert!(
            Path::new("/bin/bash").exists(),
            "the stand-in {name} needs /bin/bash, and this machine has none: it gives its \
             command and its watcher process groups of their own with bash's `set -m`, which \
             dash cannot do without a terminal"
        );
        let ended = quoted(self.path(&format!("{name}.ended")));
        let pids = quoted(self.path(&format!("{name}.pids")));
        let target = match ends {
            Ends::OneProcess => "\"$c\"",
            Ends::Group => "-- \"-$c\"",
        };
        let status = if as_timeout {
            "[ \"$s\" = 137 ] || s=124"
        } else {
            ":"
        };
        script(
            &self.path("bin").join(name),
            &format!(
                "[ -n \"$BASH_VERSION\" ] || exec /bin/bash \"$0\" \"$@\"\n\
                 printf \"%s\\n\" \"$*\" >> {}\n\
                 {usage}\n\
                 set -m\n\
                 printf \"%s\\n\" \"$$\" >> {pids}\n\
                 \"$@\" &\n\
                 c=$!\n\
                 f={ended}.$$\n\
                 (nap() {{ /bin/sh -c 'printf \"%s\\n\" \"$$\" >> \"$1\"; \
                 exec /bin/sleep \"$2\"' sh {pids} \"$1\"; }}\n\
                 nap \"$t\"\n\
                 kill -s TERM {target} 2>/dev/null || exit 0\n\
                 : > \"$f\"\n\
                 nap 1\n\
                 kill -s KILL {target} 2>/dev/null) </dev/null >/dev/null 2>&1 &\n\
                 w=$!\n\
                 printf \"%s\\n\" \"$w\" >> {pids}\n\
                 wait \"$c\"; s=$?\n\
                 kill -s KILL -- \"-$w\" 2>/dev/null; wait \"$w\"\n\
                 kill -s KILL -- \"-$w\" 2>/dev/null\n\
                 if [ -e \"$f\" ]; then rm -f \"$f\"; {status}; fi\n\
                 exit \"$s\"",
                quoted(self.path(&format!("{name}.calls")))
            ),
        );
    }

    /// A `timeout` that takes `-k 1 3` and `-k 1 5` alone (the
    /// questions, the copied daemon's `--version` and each tool's) and
    /// signals the command's process alone, as busybox's does
    /// ([`Machine::bound_stand_in`]). Anything else is refused as a
    /// usage error (125).
    fn timeout_stand_in(&self) {
        self.bound_stand_in("timeout", TIMEOUT_USAGE, Ends::OneProcess, true);
    }

    /// [`Machine::timeout_stand_in`] that signals the command's whole
    /// process group, as coreutils' does.
    fn timeout_group_stand_in(&self) {
        self.bound_stand_in("timeout", TIMEOUT_USAGE, Ends::Group, true);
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

    /// A `perl` that takes exactly what the tools' check asks of one:
    /// `-e "exit 0"` (exit 0), and `-e "<perl_watch!()>" <n>
    /// <command…>`, which it runs much as that program does: the
    /// command in a process group of its own, and after a real `<n>` s
    /// SIGTERM to the group, then SIGKILL 1 s later
    /// ([`Machine::bound_stand_in`]). It exits the command's status.
    /// Where it differs from the real watch: once the command's own
    /// process has ended, it sends the group no SIGKILL (the real watch
    /// sends one after up to 1 s when the group is not empty yet), and
    /// it takes no handshake. A stand-in in `sh` cannot prove a group is
    /// ended: `the_perl_watch_ends_a_real_tools_whole_group` runs the
    /// real program. Anything else is refused (exit 2).
    fn perl_stand_in(&self) {
        let usage = format!(
            "if [ $# = 2 ] && [ \"$1\" = -e ] && [ \"$2\" = \"exit 0\" ]; then exit 0; fi\n\
             [ \"$1\" = -e ] && [ \"$2\" = {} ] && [ $# -ge 4 ] \
             || {{ echo \"fake perl: $*\" >&2; exit 2; }}\n\
             t=$3; shift 3",
            quoted(PERL_WATCH)
        );
        self.bound_stand_in("perl", &usage, Ends::Group, false);
    }

    /// A `perl` that fails even `-e "exit 0"`: the machine has no usable
    /// `perl`.
    fn perl_refuses(&self) {
        self.stand_in_program("perl", "echo \"perl: cannot run\" >&2\nexit 1");
    }

    /// `busctl` answers the machine check's three questions: logind's
    /// `Linger` of this user and its `KillUserProcesses` (`b true`, `b
    /// false`, or nothing and exit 1 for `None`), and the `Version` of
    /// the user's own service manager (an answer, or exit 1). Anything
    /// else fails. The answers are files it reads (`busctl.<question>`,
    /// empty for none), so answering otherwise later writes no new
    /// program for macOS to look at (see [`warm`]); the stand-in itself
    /// is written only when `bin/busctl` is not it already.
    fn busctl_answers(&self, linger: Option<bool>, kills: Option<bool>, manager: bool) {
        let reading = |reading: Option<bool>| match reading {
            Some(true) => "b true\n",
            Some(false) => "b false\n",
            None => "",
        };
        let answers = [
            ("linger", reading(linger)),
            ("kills", reading(kills)),
            ("manager", if manager { "s \"252.30\"\n" } else { "" }),
        ];
        for (question, answer) in answers {
            std::fs::write(self.path(&format!("busctl.{question}")), answer).unwrap();
        }
        let file = |question: &str| quoted(self.path(&format!("busctl.{question}")));
        let body = format!(
            "printf \"%s\\n\" \"$*\" >> {}\n\
             case \"$*\" in\n{}) f={};;\n{}) f={};;\n{}) f={};;\n*) exit 1;;\nesac\n\
             IFS= read -r a < \"$f\" || exit 1\nprintf \"%s\\n\" \"$a\"",
            quoted(self.path("busctl.calls")),
            quoted(self.linger_question()),
            file("linger"),
            quoted(KILLS_QUESTION),
            file("kills"),
            quoted(MANAGER_QUESTION),
            file("manager"),
        );
        let busctl = self.path("bin").join("busctl");
        if std::fs::read_to_string(&busctl).ok() != Some(script_text(&body)) {
            script(&busctl, &body);
        }
    }

    /// The five tools on the fake machine's `PATH`, each answering
    /// `--version` alone with its line of [`TOOL_LINES`], writing the
    /// `PATH` it was given to `<name>.path`, the whole environment it
    /// was run with to `<name>.env` (`/usr/bin/env`'s lines) and the
    /// folder it was run in to `<name>.cwd`. `agy`
    /// answers only when it was given `AGY_CLI_DISABLE_AUTO_UPDATE=true`,
    /// and the others only when they were not. They are hard links to
    /// one script, which tells them apart by the name it was run by,
    /// written and run once (see [`warm`]): one file for macOS to look
    /// at, not five.
    fn tools(&self) {
        for (name, _) in TOOL_LINES {
            self.tool_in(name, &self.path("bin"));
        }
    }

    /// The stand-in of the tool `name` ([`Machine::tools`]) at
    /// `<folder>/<name>`, the folder made when it is not there: its
    /// path.
    fn tool_in(&self, name: &str, folder: &Path) -> PathBuf {
        let source = self.path("stand-in").join("tool");
        if !source.exists() {
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            let lines: String = TOOL_LINES
                .iter()
                .map(|(name, line)| format!("{name}) l={};;\n", quoted(line)))
                .collect();
            script(
                &source,
                &format!(
                    "n=${{0##*/}}\n\
                     [ \"$*\" = --version ] || exit 2\n\
                     a=\"$AGY_CLI_DISABLE_AUTO_UPDATE\"\n\
                     case \"$n\" in agy) [ \"$a\" = true ] || exit 3;; \
                     *) [ -z \"$a\" ] || exit 3;; esac\n\
                     printf \"%s\" \"$PATH\" > {scratch}/\"$n.path\"\n\
                     /usr/bin/env > {scratch}/\"$n.env\"\n\
                     pwd -P > {scratch}/\"$n.cwd\"\n\
                     case \"$n\" in\n{lines}*) exit 4;;\nesac\n\
                     printf \"%s\\n\" \"$l\"",
                    scratch = quoted(self.scratch.path())
                ),
            );
            warm(&source);
        }
        std::fs::create_dir_all(folder).unwrap();
        let placed = folder.join(name);
        let _ = std::fs::remove_file(&placed);
        std::fs::hard_link(&source, &placed).unwrap();
        placed
    }

    /// The fake machine's folders the tools' check is given as its two
    /// arguments in the place of [`super::super::FINDER_FIXED_DIRS`]
    /// (`<scratch>/fixed-0` and `<scratch>/fixed-1`, made when they are
    /// not there), so that no run of it looks in this machine's own.
    fn fixed_args(&self) -> [String; 2] {
        [0, 1].map(|i| {
            let fixed = self.path(&format!("fixed-{i}"));
            std::fs::create_dir_all(&fixed).unwrap();
            fixed.to_str().unwrap().to_owned()
        })
    }

    /// [`TOOLS_SCRIPT`] run as [`Machine::run`] runs a script, with the
    /// two folders of [`Machine::fixed_args`] and the environment `fake-ssh`
    /// gives a command, `env` added to it.
    fn run_tools(&self, env: &[(&str, &str)]) -> String {
        let fixed = self.fixed_args();
        let nonce = new_nonce();
        let words = [
            ShellWord::new(&nonce).unwrap(),
            ShellWord::new(&fixed[0]).unwrap(),
            ShellWord::new(&fixed[1]).unwrap(),
        ];
        self.warm_questions();
        let mut login = self.login(&["/bin/sh"], &stdin_command(&words));
        login.envs(env.iter().copied());
        let raw = self.output_of_piped(&["/bin/sh"], login, TOOLS_SCRIPT.as_str().as_bytes());
        unwrap_framed(&raw, &nonce)
    }

    /// The stand-in `agy` prints `prints` for its `--version`, then runs
    /// a 30 s sleep as a child and waits for it, as a wrapper script
    /// runs its real program: the sleep holds the output open for as
    /// long as it lives, whatever ends the wrapper. It writes its own
    /// pid to `hung.pid` and the sleep writes its own to `hung.child`.
    /// With `ignores_term`, both ignore SIGTERM, and only SIGKILL ends
    /// them. It does all this only when it was given
    /// `AGY_CLI_DISABLE_AUTO_UPDATE=true`; else it exits 3 at once.
    fn agy_hangs_in_a_child(&self, prints: &str, ignores_term: bool) {
        let ignore = if ignores_term { "trap \"\" TERM" } else { ":" };
        self.stand_in_program(
            "agy",
            &format!(
                "[ \"$AGY_CLI_DISABLE_AUTO_UPDATE\" = true ] || exit 3\n\
                 {ignore}\n\
                 printf \"%s\" \"$$\" > {}\nprintf \"%s\" {}\n\
                 /bin/sh -c 'printf \"%s\" \"$$\" > \"$1\"; exec /bin/sleep 30' sh {}",
                quoted(self.path("hung.pid")),
                quoted(prints),
                quoted(self.path("hung.child")),
            ),
        );
    }

    /// The stand-in `agy` prints its line and ends at once with exit
    /// 0, leaving a 30 s sleep it started in the background, which
    /// holds the output open for as long as it lives (its pid in
    /// `hung.child`). It does so only when it was given
    /// `AGY_CLI_DISABLE_AUTO_UPDATE=true`; else it exits 3 at once.
    fn agy_leaves_a_child(&self) {
        self.stand_in_program(
            "agy",
            &format!(
                "[ \"$AGY_CLI_DISABLE_AUTO_UPDATE\" = true ] || exit 3\n\
                 printf \"%s\\n\" 1.5.18\n\
                 /bin/sleep 30 &\nprintf \"%s\" \"$!\" > {}\nexit 0",
                quoted(self.path("hung.child")),
            ),
        );
    }

    /// The process `hung.child` names, which a bound that ends one
    /// process leaves behind, is ended by the test itself, and gone
    /// within 10 s ([`running`]: launchd or init reaps it).
    fn end_the_child(&self) {
        let pid = std::fs::read_to_string(self.path("hung.child")).unwrap();
        let pid = pid.trim();
        let raw = rustix::process::Pid::from_raw(pid.parse().unwrap()).unwrap();
        let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while running(pid) {
            assert!(
                std::time::Instant::now() < deadline,
                "the child is still there"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// `df -Pk <folder>` prints its header and then `line`. The line is
    /// a file it reads (`df.line`), and the stand-in itself is written
    /// only when `bin/df` is not it already, as in
    /// [`Machine::busctl_answers`].
    fn df_answers(&self, line: &str) {
        std::fs::write(self.path("df.line"), format!("{line}\n")).unwrap();
        let body = format!(
            "printf \"%s\\n\" \"$*\" >> {}\n\
             [ $# = 2 ] && [ \"$1\" = -Pk ] || exit 2\n\
             echo \"Filesystem 1024-blocks Used Available Capacity Mounted on\"\n\
             cat {}",
            quoted(self.path("df.calls")),
            quoted(self.path("df.line"))
        );
        let df = self.path("bin").join("df");
        if std::fs::read_to_string(&df).ok() != Some(script_text(&body)) {
            script(&df, &body);
        }
    }

    /// `df -P <folder>` (and `df -Pk`, the free space's) prints its
    /// header and then `plugins` for a folder named `plugins`, `other`
    /// for any other, the parent `<folder>/..` included unless
    /// [`Machine::df_parent`] said otherwise since: a stand-in for a
    /// folder mounted from another file system, which a test cannot
    /// make. The lines are files it reads (`df.plugins`, `df.other`,
    /// `df.parent`), as in [`Machine::df_answers`]; it appends its
    /// arguments to `df.calls`. With `fails`, it prints the same and
    /// then exits 1.
    fn df_lines(&self, other: &str, plugins: &str, fails: bool) {
        std::fs::write(self.path("df.other"), format!("{other}\n")).unwrap();
        std::fs::write(self.path("df.plugins"), format!("{plugins}\n")).unwrap();
        std::fs::write(self.path("df.status"), if fails { "1\n" } else { "0\n" }).unwrap();
        let _ = std::fs::remove_file(self.path("df.parent"));
        let body = format!(
            "printf \"%s\\n\" \"$*\" >> {}\n\
             [ $# = 2 ] || exit 2\n\
             case \"$1\" in -P|-Pk) ;; *) exit 2;; esac\n\
             echo \"Filesystem 1024-blocks Used Available Capacity Mounted on\"\n\
             case \"$2\" in */..) f={parent};; */plugins) f={plugins};; *) f={other};; esac\n\
             [ -f \"$f\" ] || f={other}\ncat \"$f\"\n\
             read -r s < {status}\nexit \"$s\"",
            quoted(self.path("df.calls")),
            parent = quoted(self.path("df.parent")),
            plugins = quoted(self.path("df.plugins")),
            other = quoted(self.path("df.other")),
            status = quoted(self.path("df.status"))
        );
        let df = self.path("bin").join("df");
        if std::fs::read_to_string(&df).ok() != Some(script_text(&body)) {
            script(&df, &body);
        }
    }

    /// From now on the fake machine has none of `names`: its `sh` runs
    /// the shell under test with a `PATH` of the machine's own `bin`
    /// and `<scratch>/system-<names>`, which holds a link to each
    /// program of `/usr/bin` and `/bin` but those (the first of each
    /// name, as `PATH` finds it). A stand-in of one of them in `bin` is
    /// removed; one put there later is found first.
    fn without_programs(&self, names: &[&str]) {
        for name in names {
            let _ = std::fs::remove_file(self.path("bin").join(name));
        }
        let system = self.path(&format!("system-{}", names.join("-")));
        std::fs::create_dir_all(&system).unwrap();
        for folder in ["/usr/bin", "/bin"] {
            for entry in std::fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let link = system.join(entry.file_name());
                let left_out = names.iter().any(|name| entry.file_name() == **name);
                if !left_out && std::fs::symlink_metadata(&link).is_err() {
                    std::os::unix::fs::symlink(entry.path(), &link).unwrap();
                }
            }
        }
        script(
            &self.path("bin").join("sh"),
            &format!(
                "PATH={}:{}\nexport PATH\nexec {} \"$@\"",
                quoted(self.path("bin")),
                quoted(&system),
                self.shell
            ),
        );
    }

    /// `stat -c %d <folder>` prints `parent` for a folder's parent
    /// (`<folder>/..`), `plugins` for a folder named `plugins`, `other`
    /// for any other, as GNU's and busybox's print a device number;
    /// anything else fails.
    fn stat_says(&self, parent: &str, other: &str, plugins: &str) {
        self.stand_in_program(
            "stat",
            &format!(
                "[ $# = 3 ] && [ \"$1 $2\" = \"-c %d\" ] || exit 1\n\
                 case \"$3\" in */..) printf \"%s\\n\" {};; \
                 */plugins) printf \"%s\\n\" {};; *) printf \"%s\\n\" {};; esac",
                quoted(parent),
                quoted(plugins),
                quoted(other)
            ),
        );
    }

    /// From now on `df -P <folder>/..` prints `line` (see
    /// [`Machine::df_lines`]).
    fn df_parent(&self, line: &str) {
        std::fs::write(self.path("df.parent"), format!("{line}\n")).unwrap();
    }

    /// `find <folder>` (without `-xdev`) lists one entry more than this
    /// machine's `find` does, as where a file system with something in
    /// it is mounted deep in the folder; with `fails`, every `find`
    /// exits 1 and lists nothing. Any other `find` is this machine's.
    fn find_says(&self, fails: bool) {
        let body = if fails {
            "exit 1"
        } else {
            "if [ $# = 1 ]; then /usr/bin/find \"$1\"; echo \"$1/plugins/deep/x\"; exit 0; fi\n\
             exec /usr/bin/find \"$@\""
        };
        self.stand_in_program("find", body);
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

    /// The pids still running ([`running`]) of the processes that wrote
    /// `hung.pid` and `hung.child` and of every process the stand-in
    /// `timeout` wrote to `timeout.pids` and the stand-in `perl` to
    /// `perl.pids`.
    fn left_running(&self) -> Vec<String> {
        let text = |name: &str| std::fs::read_to_string(self.path(name)).unwrap_or_default();
        let (hung, child) = (text("hung.pid"), text("hung.child"));
        let (started, watched) = (text("timeout.pids"), text("perl.pids"));
        hung.lines()
            .chain(child.lines())
            .chain(started.lines())
            .chain(watched.lines())
            .filter(|line| running(line))
            .map(str::to_owned)
            .collect()
    }

    /// [`Machine::left_running`] is `expected`, looked at again every
    /// 20 ms for up to 2 s: a signal a bound sent may not have been
    /// delivered yet when the run's answer comes back (a process that
    /// has ended and waits to be reaped already counts as gone, see
    /// `running`). The window is shorter than every sleep the stand-ins
    /// start, so one a stand-in failed to end is still there at its end.
    /// Else it fails with what `ps` says of each process left.
    fn assert_left(&self, expected: &[String], what: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let left = self.left_running();
            if left == expected {
                return;
            }
            if std::time::Instant::now() >= deadline {
                let ps = Command::new("/bin/ps")
                    .args(["-o", "pid,ppid,stat,command", "-p", &left.join(",")])
                    .output()
                    .unwrap();
                panic!(
                    "{what}: left running: {left:?}, not {expected:?}\n{}",
                    String::from_utf8_lossy(&ps.stdout)
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// [`Machine::assert_left`] with nothing left.
    fn assert_nothing_left(&self, what: &str) {
        self.assert_left(&[], what);
    }

    /// The pid `systemd-run` last ran a command in, if it ran one.
    fn systemd_run_pid(&self) -> Option<String> {
        std::fs::read_to_string(self.path("systemd-run.pid")).ok()
    }

    /// `<home>/bin/smithagentsd` is a script of `body`.
    fn program(&self, home: &Path, body: &str) {
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let wrapped = format!("if [ \"$1\" = --help ]; then exit 0; fi\n{body}");
        script(&bin.join("smithagentsd"), &wrapped);
    }

    /// A stand-in daemon in `home`: it says its version; started, it
    /// writes its arguments to `smithagentsd.args` in the folder above
    /// its own (the home, never `bin`: see [`RECORDS`]), one per line,
    /// its `PATH` to `smithagentsd.path`, its own pid to
    /// `smithagentsd.pid` (its lockfile names this test's process, so
    /// the lockfile says nothing of who launched it) and a line to
    /// `smithagentsd.launches`, then a lockfile naming this test's
    /// process, and stays while `hold` is there.
    fn stand_in(&self, home: &Path) {
        self.program(
            home,
            &format!(
                "if [ \"$1\" = --help ]; then exit 0; fi\n\
                 if [ \"$1\" = --version ]; then echo \"smithagentsd 0.1.0 protocol 2\"; exit 0; fi\n\
                 {RECORDS}\n\
                 printf \"%s\\n\" \"$@\" > \"$r.args\"\n\
                 printf \"%s\" \"$PATH\" > \"$r.path\"\n\
                 printf \"%s\" \"$$\" > \"$r.pid\"\n\
                 echo launched >> \"$r.launches\"\n\
                 printf \"%s\" {} > \"$2/run/daemon.json\"\n\
                 {}",
                quoted(lockfile_of(std::process::id())),
                self.stay()
            ),
        );
    }

    /// `ps -p <pid> -o comm=` answers, as macOS's does, the path a
    /// process was started by for each pid a stand-in of
    /// [`Machine::own_stand_in_at`] wrote to `daemons` (a line `<pid>
    /// <path>` each); for any other pid, nothing and exit 1, as for a
    /// pid that is gone. `ps -p <pid> -o stat=` is this machine's own
    /// answer ([`PS_STAT`]): a stand-in that ended and was not reaped
    /// is `Z` there. Any other arguments fail.
    fn ps_knows_the_daemons(&self) {
        let daemons = quoted(self.path("daemons"));
        script(
            &self.path("bin").join("ps"),
            &format!(
                "{PS_STAT}\n\
                 [ \"$1\" = -p ] && [ \"$3\" = -o ] && [ \"$4\" = comm= ] && [ $# = 4 ] \
                 || {{ echo \"fake ps: $*\" >&2; exit 2; }}\n\
                 [ -f {daemons} ] || exit 1\n\
                 while read -r pid path; do \
                 if [ \"$pid\" = \"$2\" ]; then printf \"%s\\n\" \"$path\"; exit 0; fi; \
                 done < {daemons}\nexit 1"
            ),
        );
    }

    /// The machine's one stand-in daemon of its own (see
    /// [`Machine::own_stand_in_at`]) in `<home>/bin`, saying this
    /// build's line of the tests (`smithagentsd 0.1.0 protocol 2`), and
    /// what SIGTERM does to it from now on.
    fn own_stand_in(&self, home: &Path, term: OnTerm) {
        self.on_term(term);
        self.place_stand_in(&home.join("bin"));
    }

    /// What SIGTERM does to the stand-ins of
    /// [`Machine::own_stand_in_at`] started from now on.
    fn on_term(&self, term: OnTerm) {
        let word = match term {
            OnTerm::Ends => "ends",
            OnTerm::Ignores => "ignores",
            OnTerm::BecomesAnother => "another",
            OnTerm::WritesTheTable => "table",
        };
        std::fs::write(self.path("on-term"), word).unwrap();
    }

    /// `<folder>/smithagentsd` is the machine's one stand-in daemon of
    /// its own, a hard link to a file written and run once (see
    /// [`warm`]): macOS looks at each new file the first time it runs,
    /// for a tenth of a second or more, and longer while other tests
    /// do the same, but not at another link to one it looked at.
    fn place_stand_in(&self, folder: &Path) {
        let source = self.path("stand-in").join("smithagentsd");
        if !source.exists() {
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            self.own_stand_in_at(source.parent().unwrap(), STAND_IN_LINE);
            warm(&source);
        }
        std::fs::create_dir_all(folder).unwrap();
        let placed = folder.join("smithagentsd");
        let _ = std::fs::remove_file(&placed);
        std::fs::hard_link(&source, &placed).unwrap();
    }

    /// A stand-in daemon in `folder` that is a process of its own, as a
    /// real daemon is, so a stop may signal it (never this test's
    /// process). `--version` prints `version_line` (with `""`, nothing,
    /// and it exits 126). Started, it writes [`Machine::stand_in`]'s
    /// files beside itself, then `<its pid> <its path>` to `daemons` (see
    /// [`Machine::ps_knows_the_daemons`]) and a lockfile naming itself,
    /// and stays while `hold` is there, a minute at most. What SIGTERM
    /// does to it is what `on-term` said when it started
    /// ([`Machine::on_term`]; it ends when there is none), at once: it
    /// waits for each of its sleeps with `wait`, which a trapped signal
    /// ends.
    fn own_stand_in_at(&self, folder: &Path, version_line: &str) {
        let version = if version_line.is_empty() {
            "exit 126".to_owned()
        } else {
            format!("printf \"%s\\n\" {}; exit 0", quoted(version_line))
        };
        let lockfile = lockfile_of(0).replace("\"pid\":0,", "\"pid\":%s,");
        let daemons = quoted(self.path("daemons"));
        script(
            &folder.join("smithagentsd"),
            &format!(
                "if [ \"$1\" = --help ]; then exit 0; fi\n\
                 if [ \"$1\" = --version ]; then {version}; fi\n\
                 {RECORDS}\n\
                 printf \"%s\\n\" \"$@\" > \"$r.args\"\n\
                 printf \"%s\" \"$PATH\" > \"$r.path\"\n\
                 printf \"%s\" \"$$\" > \"$r.pid\"\n\
                 echo launched >> \"$r.launches\"\n\
                 t=ends; [ -f {on_term} ] && read -r t < {on_term}\n\
                 case \"$t\" in ignores) trap \"\" TERM;; another) trap \": > {daemons}\" TERM;; \
                 table) trap \"cat {next} > {table}; rm -f \\\"\\$2/run/daemon.json\\\"; exit 0\" TERM;; \
                 *) trap \"rm -f \\\"\\$2/run/daemon.json\\\"; exit 0\" TERM;; esac\n\
                 printf \"%s %s\\n\" \"$$\" \"$0\" >> {daemons}\n\
                 printf {} \"$$\" > \"$2/run/daemon.json\"\n\
                 n=0; while [ -e {} ] && [ $n -lt 600 ]; do /bin/sleep 0.1 & wait $!; n=$((n+1)); done",
                quoted(lockfile),
                quoted(self.path("hold")),
                on_term = quoted(self.path("on-term")),
                next = quoted(self.path("mountinfo.next")),
                table = quoted(self.path("mountinfo")),
            ),
        );
    }

    /// The stand-in of `<home>/bin` started by this test itself, with a
    /// start's arguments, once it wrote its lockfile: a child of this
    /// process, which no one reaps until the test does. Once a signal
    /// has ended it, it is in state `Z` until then, which `kill -0`
    /// still finds: a daemon that ended where nothing reaps it.
    fn own_child(&self, home: &Path) -> Reaped {
        self.own_child_of(&home.join("bin").join("smithagentsd"), home)
    }

    /// [`Machine::own_child`] of the stand-in `program`, which may be
    /// anywhere, as the daemon of `home`.
    fn own_child_of(&self, program: &Path, home: &Path) -> Reaped {
        std::fs::create_dir_all(home.join("run")).unwrap();
        let lock = home.join("run").join("daemon.json");
        let _ = std::fs::remove_file(&lock);
        let child = Command::new(program)
            .arg("--home")
            .arg(home)
            .arg("--no-idle-exit")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let child = Reaped(child);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !lock.exists() {
            assert!(std::time::Instant::now() < deadline, "no lockfile");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child
    }

    /// [`Machine::own_child`], reaped by a thread of this test as soon
    /// as it ends, so `kill -0` finds it gone at once: the thread ends
    /// with it. (It ends by itself too, once `hold` is gone.)
    fn own_child_reaped(&self, home: &Path) -> std::thread::JoinHandle<()> {
        let mut child = self.own_child(home);
        std::thread::spawn(move || {
            let _ = child.0.wait();
        })
    }

    /// A `sleep` that takes no time and writes what it was asked to
    /// `slept`, in every shell: a function the stand-in `sh` defines
    /// before the script, of builtins alone, which a function's name
    /// takes over a builtin's (ksh93's `sleep` is one) and a program's,
    /// as in [`Machine::jobs_prints`]. A stop's 85 ticks then cost what
    /// its looks cost. While the file `whole` is there, it refuses `0.2`
    /// as a `sleep` without fractions does
    /// ([`Machine::whole_seconds_only`]). A `kill` function beside it
    /// sends nothing while the file `deaf` is there
    /// ([`Machine::deaf_to_signals`]), and is the shell's own `kill`
    /// otherwise and for `kill -0` always.
    fn quick_sleep(&self) {
        script(
            &self.path("bin").join("sh"),
            &format!(
                "helpers='sleep() {{ printf \"%s\\n\" \"$1\" >> {slept}; \
                 [ -f {whole} ] || return 0; [ \"$1\" = 1 ]; }}; \
                 kill() {{ if [ -f {deaf} ] && [ \"$1\" = -s ]; then return 0; fi; \
                 command kill \"$@\"; }}; '\n\
                 if [ \"$1\" = -c ]; then\n\
                   s=\"$2\"; shift 2\n\
                   exec {} -c \"$helpers$s\" \"$@\"\n\
                 elif [ \"$1\" = -s ]; then\n\
                   shift\n\
                   {{ printf '%s\\n' \"$helpers\"; cat; }} | exec {} -s \"$@\"\n\
                 else\n\
                   echo \"stand-in sh: $*\" >&2; exit 2\n\
                 fi",
                self.shell,
                self.shell,
                slept = self.path("slept").display(),
                whole = self.path("whole").display(),
                deaf = self.path("deaf").display(),
            ),
        );
    }

    /// From now on the quick `sleep` refuses `0.2`.
    fn whole_seconds_only(&self) {
        std::fs::write(self.path("whole"), "").unwrap();
    }

    /// From now on (`true`) the scripts' `kill -s TERM` and `kill -s
    /// KILL` send nothing, and `kill -0` still answers whether the
    /// process is there: a daemon that does not stop, which this test
    /// can still end. With `false`, `kill` is the shell's own again.
    /// Needs [`Machine::quick_sleep`], whose `sh` defines that `kill`.
    fn deaf_to_signals(&self, deaf: bool) {
        if deaf {
            std::fs::write(self.path("deaf"), "").unwrap();
        } else {
            std::fs::remove_file(self.path("deaf")).unwrap();
        }
    }

    /// What the quick `sleep` was asked since the last look, and
    /// forgets it.
    fn ticks(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.path("slept")).unwrap_or_default();
        let _ = std::fs::remove_file(self.path("slept"));
        text.lines().map(str::to_owned).collect()
    }

    /// A bundle's tar stream ([`write_tar`]) made from a folder named
    /// `name` of the fake machine's scratch: a stand-in of
    /// [`Machine::own_stand_in_at`] saying `version_line`, and
    /// `plugins/a/` with `lib.so` (0755) and `plugin.toml` (0644).
    fn bundle_stream(&self, name: &str, version_line: &str) -> Vec<u8> {
        let folder = self.path(name);
        std::fs::create_dir_all(&folder).unwrap();
        self.own_stand_in_at(&folder, version_line);
        self.stream_of(&folder)
    }

    /// [`Machine::bundle_stream`] with a `smithagentsd` whose
    /// `--version` never ends (SIGTERM ends it), having written its pid
    /// to `hung.pid`.
    fn hanging_bundle_stream(&self, name: &str) -> Vec<u8> {
        let folder = self.path(name);
        std::fs::create_dir_all(&folder).unwrap();
        script(
            &folder.join("smithagentsd"),
            &format!(
                "printf \"%s\" \"$$\" > {}\nexec /bin/sleep 30",
                quoted(self.path("hung.pid"))
            ),
        );
        self.stream_of(&folder)
    }

    /// The tar stream of `folder`, its `smithagentsd` there already,
    /// with `plugins/a/` of `lib.so` (0755) and `plugin.toml` (0644).
    fn stream_of(&self, folder: &Path) -> Vec<u8> {
        let plugin = folder.join("plugins").join("a");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("lib.so"), "not a library\n").unwrap();
        std::fs::set_permissions(
            plugin.join("lib.so"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::fs::write(plugin.join("plugin.toml"), "id = \"a\"\n").unwrap();
        std::fs::set_permissions(
            plugin.join("plugin.toml"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let mut stream = Vec::new();
        write_tar(&Bundle::read(folder).unwrap(), &mut stream).unwrap();
        stream
    }

    /// What a stand-in that stays alive runs: rounds of the real
    /// `/bin/sleep` while `hold` is there, a minute at most.
    fn stay(&self) -> String {
        format!(
            "n=0; while [ -e {} ] && [ $n -lt 600 ]; do /bin/sleep 0.1; n=$((n+1)); done",
            quoted(self.path("hold"))
        )
    }

    /// How many times a stand-in in `home`'s `bin` was started, those
    /// `bin` held before an activation included ([`RECORDS`]).
    fn launches(&self, home: &Path) -> usize {
        std::fs::read_to_string(home.join("smithagentsd.launches"))
            .map_or(0, |text| text.lines().count())
    }

    fn started_args(&self, home: &Path) -> Vec<String> {
        let args = std::fs::read_to_string(home.join("smithagentsd.args"));
        args.unwrap().lines().map(str::to_owned).collect()
    }

    fn started_path(&self, home: &Path) -> String {
        std::fs::read_to_string(home.join("smithagentsd.path")).unwrap()
    }

    /// The pid of the stand-in daemon last started in `home`.
    fn started_pid(&self, home: &Path) -> String {
        std::fs::read_to_string(home.join("smithagentsd.pid")).unwrap()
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
    /// shell `login` with `-c` piping `script` to `sh -s --`.
    fn run_in(&self, login: &[&str], script: Script, args: &[&str]) -> String {
        self.run_text_in(login, script.as_str(), args)
    }

    fn run_text_in(&self, login: &[&str], text: &str, args: &[&str]) -> String {
        let nonce = new_nonce();
        let mut words = Vec::with_capacity(args.len() + 1);
        words.push(ShellWord::new(&nonce).unwrap());
        words.extend(args.iter().map(|a| ShellWord::new(a).unwrap()));
        self.warm_questions();
        let cmd = self.login(login, &stdin_command(&words));
        let raw = self.output_of_piped(login, cmd, text.as_bytes());
        unwrap_framed(&raw, &nonce)
    }

    /// A script's `text` changed by a test, with `args`, as
    /// [`Machine::run`] runs a script.
    fn run_text(&self, text: &str, args: &[&str]) -> String {
        self.run_text_in(&["/bin/sh"], text, args)
    }

    /// [`Machine::run`] with `input` as the script's standard input, as
    /// `ssh` hands a copy's stream to it (a file of the fake machine,
    /// written first).
    fn run_fed(&self, _script: Script, args: &[&str], input: &[u8]) -> String {
        let nonce = new_nonce();
        let mut words = Vec::with_capacity(args.len() + 1);
        words.push(ShellWord::new(&nonce).unwrap());
        words.extend(args.iter().map(|a| ShellWord::new(a).unwrap()));
        let fed = self.path("input");
        std::fs::write(&fed, input).unwrap();
        self.warm_questions();
        let mut login = self.login(&["/bin/sh"], &copy_command(&words));
        login.stdin(std::fs::File::open(&fed).unwrap());
        let raw = self.output_of(&["/bin/sh"], login);
        unwrap_framed(&raw, &nonce)
    }

    /// What `shell` prints when fed `stdin_bytes` over an OS pipe (non-seekable,
    /// matching SSH stdin).
    fn output_of_piped(&self, login: &[&str], mut shell: Command, stdin_bytes: &[u8]) -> String {
        use std::io::Write;
        let (stdout, stderr) = (self.path("run.out"), self.path("run.err"));
        let mut child = shell
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(&stdout).unwrap())
            .stderr(std::fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        let mut child_stdin = child.stdin.take().unwrap();
        let status = std::thread::scope(|s| {
            s.spawn(move || {
                let _ = child_stdin.write_all(stdin_bytes);
            });
            child.wait().unwrap()
        });
        let (stdout, stderr) = (
            std::fs::read(stdout).unwrap(),
            std::fs::read(stderr).unwrap(),
        );
        self.answer(login, status, &stdout, &stderr)
    }

    /// What `shell`, the login shell `login` set to run a command,
    /// prints on its standard output once it ended, as
    /// [`Machine::answer`] takes it. Its standard output and error go
    /// to files of the machine, not pipes, as in [`Machine::timed_start`]:
    /// on macOS a new pipe gets its close-on-exec flag only after it is
    /// made, so a process another test thread starts in between (a
    /// stand-in daemon that stays up to a minute) can inherit its write
    /// end, and `Command::output` would then wait for that process too.
    fn output_of(&self, login: &[&str], mut shell: Command) -> String {
        let (stdout, stderr) = (self.path("run.out"), self.path("run.err"));
        let status = shell
            .stdout(std::fs::File::create(&stdout).unwrap())
            .stderr(std::fs::File::create(&stderr).unwrap())
            .status()
            .unwrap();
        let (stdout, stderr) = (
            std::fs::read(stdout).unwrap(),
            std::fs::read(stderr).unwrap(),
        );
        self.answer(login, status, &stdout, &stderr)
    }

    /// The stand-ins a 3 s `timeout` runs, `busctl` and `systemd-run`,
    /// and those a 5 s bound runs, the five tools, and the `perl` that
    /// bounds them, are run once (see [`warm`]) as they are now, just
    /// before the fake machine runs anything: the ones a test replaced
    /// or took away before then are never run.
    fn warm_questions(&self) {
        self.warm_bin(&["busctl", "systemd-run", "perl"]);
        self.warm_bin(&TOOL_LINES.map(|(name, _)| name));
    }

    /// Each of `names` that is in the fake machine's `bin` is run once
    /// (see [`warm`]), unless that same file was already (a hard link
    /// to one that was is the same file).
    fn warm_bin(&self, names: &[&str]) {
        for name in names {
            let path = self.path("bin").join(name);
            let Ok(found) = std::fs::metadata(&path) else {
                continue;
            };
            let file = (found.ino(), found.mtime(), found.mtime_nsec());
            if self.warmed.lock().unwrap().insert(file) {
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
        use std::io::Write;
        self.warm_bin(&["sh", "ps", "timeout", "busctl", "systemd-run"]);
        warm(&self.path("login-sh"));
        let daemon = self.daemon_home().join("bin").join("smithagentsd");
        if daemon.exists() {
            warm(&daemon);
        }
        let nonce = new_nonce();
        let words = [
            ShellWord::new(&nonce).unwrap(),
            ShellWord::new(home).unwrap(),
            ShellWord::new(listen).unwrap(),
        ];
        let command = stdin_command(&words);
        let (stdout, stderr) = (self.path("start.out"), self.path("start.err"));
        let began = std::time::Instant::now();
        let mut child = self
            .login(&["/bin/sh"], &command)
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(&stdout).unwrap())
            .stderr(std::fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        let mut child_stdin = child.stdin.take().unwrap();
        let status = std::thread::scope(|s| {
            s.spawn(move || {
                let _ = child_stdin.write_all(START_SCRIPT.as_str().as_bytes());
            });
            child.wait().unwrap()
        });
        let took = began.elapsed();
        let (stdout, stderr) = (
            std::fs::read(stdout).unwrap(),
            std::fs::read(stderr).unwrap(),
        );
        let raw = self.answer(&["/bin/sh"], status, &stdout, &stderr);
        (unwrap_framed(&raw, &nonce), took)
    }

    /// [`TOOLS_SCRIPT`], run as [`Machine::run_tools`] runs it, and how
    /// long it took, every stand-in it runs (`sh`, `timeout`, `perl`,
    /// the tools and the login shell) run once first (see [`warm`]).
    fn timed_tools(&self) -> (String, std::time::Duration) {
        self.warm_bin(&["sh", "timeout"]);
        self.warm_questions();
        warm(&self.path("login-sh"));
        let began = std::time::Instant::now();
        let out = self.run_tools(&[]);
        (out, began.elapsed())
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        // Every stand-in ends within a tenth of a second.
        let _ = std::fs::remove_file(self.path("hold"));
    }
}

/// The version line the tests' stand-in daemons say.
const STAND_IN_LINE: &str = "smithagentsd 0.1.0 protocol 2";

/// How a stand-in daemon names its records: `r` is
/// `<the folder above its own>/smithagentsd`, the daemon home's for
/// `<home>/bin/smithagentsd`. Never `bin` itself: a `bin` holding
/// anything but the daemon's program and its plugins is not
/// SmithAgents' own, and no copy or activation touches it.
const RECORDS: &str = "r=\"${0%/*/*}/smithagentsd\"";

/// The first line of a fake `ps` that knows processes: `ps -p <pid> -o
/// stat=` is answered by this machine's own `ps`, so a process of a
/// test that ended and was not reaped is in state `Z` (macOS prints `Z`
/// and blanks), and any other is not.
const PS_STAT: &str = "if [ $# = 4 ] && [ \"$1\" = -p ] && [ \"$3 $4\" = \"-o stat=\" ]; then \
     exec /bin/ps -p \"$2\" -o stat=; fi";

/// Each tool the tools' check looks for, and the line its stand-in
/// ([`Machine::tools`]) says for `--version`, in the check's order.
const TOOL_LINES: [(&str, &str); 5] = [
    ("git", "git version 2.43.0"),
    ("mise", "2026.10.19 macos-arm64 (2026-10-19)"),
    ("claude", "2.1.332 (Claude Code)"),
    ("agy", "1.5.18"),
    ("codex", "codex-cli 0.151.0"),
];

/// What the stand-in `timeout`s take: `-k 1 3` or `-k 1 5`, then the
/// command ([`Machine::bound_stand_in`]). The login shell's probe
/// (`-k 1 5 <login-sh> -l…`) is given 30 real seconds, not 5: the
/// product's 5 s stays, but a loaded machine can take longer than that
/// to start even a stand-in shell, and the tests that use this
/// stand-in prove what the probe reads, not that it runs out. A hung
/// login shell is still ended, after 30 s. Every other command keeps
/// its stated bound, so the tools' hung-command proofs still run out
/// at 5 s.
const TIMEOUT_USAGE: &str = "case \"$1 $2 $3\" in \"-k 1 3\"|\"-k 1 5\") ;; \
     *) echo \"fake timeout: $*\" >&2; exit 125;; esac\nt=$3; shift 3\n\
     case \"$1 $2\" in */login-sh\\ -l*) t=30;; esac";

/// What a stand-in bound's SIGTERM and SIGKILL reach.
#[derive(Debug, Clone, Copy)]
enum Ends {
    /// The command's process alone (busybox's `timeout`).
    OneProcess,
    /// The command's whole process group (coreutils' `timeout`, the
    /// tools' `perl` watch).
    Group,
}

/// The arguments of `busctl` that ask logind whether it ends a user's
/// processes at logout.
const KILLS_QUESTION: &str = "--timeout=2 get-property org.freedesktop.login1 \
     /org/freedesktop/login1 org.freedesktop.login1.Manager KillUserProcesses";

/// The arguments of `busctl` that ask the user's own service manager
/// for its version.
const MANAGER_QUESTION: &str = "--user --timeout=2 get-property org.freedesktop.systemd1 \
     /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager Version";

/// What SIGTERM does to a stand-in of [`Machine::own_stand_in_at`].
#[derive(Debug, Clone, Copy)]
enum OnTerm {
    /// It removes its lockfile and ends, as a daemon does.
    Ends,
    /// Nothing: only SIGKILL ends it.
    Ignores,
    /// It goes on, and from then on `ps` knows no daemon by its pid, as
    /// when the pid went to another program meanwhile.
    BecomesAnother,
    /// As [`OnTerm::Ends`], having first put `mountinfo.next` in the
    /// place of the machine's `mountinfo`: a mount made while the
    /// activation's stop waits.
    WritesTheTable,
}

/// A child of this test's process, killed and reaped when dropped, so
/// none outlives its test.
struct Reaped(std::process::Child);

impl Reaped {
    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// Sends the child SIGTERM and waits, up to 10 s, until it has
    /// ended and waits to be reaped (state `Z`, see [`running`]): its
    /// pid.
    fn ended_unreaped(&self) -> String {
        let pid = self.pid().to_string();
        let raw = rustix::process::Pid::from_raw(self.pid().try_into().unwrap()).unwrap();
        rustix::process::kill_process(raw, rustix::process::Signal::TERM).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while running(&pid) {
            assert!(std::time::Instant::now() < deadline, "{pid} did not end");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(alive(&pid), "{pid} was reaped");
        pid
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Whether the process `pid` still runs: it is there (`kill -0`, which
/// sends nothing) and is no zombie, a process that has ended and waits
/// for its parent (or launchd, or init) to reap it. A zombie's state is
/// `Z`: on Linux the field after the command's closing parenthesis in
/// `/proc/<pid>/stat` (a file that has gone since `kill -0` means the
/// process has too); on macOS, which has no `/proc`, the first letter
/// of `ps -o stat= -p <pid>` (no `ps` there, or no answer: still
/// running, as `kill -0` said).
fn running(pid: &str) -> bool {
    if !alive(pid) {
        return false;
    }
    let pid = pid.trim();
    let state = if cfg!(target_os = "linux") {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat
                .rsplit_once(')')
                .map(|(_, rest)| rest.trim_start().to_owned())
                .unwrap_or_default(),
            Err(_) => return false,
        }
    } else {
        Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .map(|ps| String::from_utf8_lossy(&ps.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    !state.starts_with('Z')
}

/// Whether the process `pid` is there (`kill -0`, which sends nothing):
/// a zombie is.
fn alive(pid: &str) -> bool {
    let pid = rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
    rustix::process::test_kill_process(pid).is_ok()
}

fn quoted(text: impl AsRef<Path>) -> String {
    let text = text.as_ref().to_str().unwrap();
    assert!(!text.contains('\''), "{text}");
    format!("'{text}'")
}

/// `path` is a script of `body`. Its first line ends it at once when
/// `STAND_IN_WARM_UP` is set (see [`warm`]); nothing the fake machine
/// runs has that variable, since its environment is cleared. Whatever
/// was at `path` is removed first, so a hard link there to a stand-in
/// of another name ([`Machine::tools`], [`Machine::place_stand_in`])
/// leaves that stand-in as it was.
fn script(path: &Path, body: &str) {
    let _ = std::fs::remove_file(path);
    std::fs::write(path, script_text(body)).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The whole text [`script`] writes for `body`.
fn script_text(body: &str) -> String {
    format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n{body}\n")
}

// A stand-in that a 3 s `timeout` or a timed start runs is run once first,
// where nothing is timed, by the shared `warm` ([`Machine::warm_questions`],
// [`Machine::timed_start`]): it runs only a stand-in that carries the guard.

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
        let made = mode(&run);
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
        // A `run` the start did not make keeps its mode.
        assert_eq!(mode(&run), made, "{shell}");
    }
}

/// The start makes `run` private (0700) only when it makes it: one that
/// is there already is the owner's to keep as it is (with a home of
/// `/var` and a root login, `run` would be the system's own).
#[test]
fn the_run_folder_is_made_private_only_by_the_start_that_makes_it() {
    for shell in shells() {
        let m = Machine::new(shell);
        for (typed, there) in [("~/made", false), ("~/there", true)] {
            let home = m.home().join(&typed[2..]);
            m.stand_in(&home);
            m.this_process_is_the_daemon_of(&home);
            let run = home.join("run");
            if there {
                std::fs::create_dir(&run).unwrap();
                std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let out = m.start(typed, "");
            assert_eq!(
                parse_start(&out, None),
                Ok(this_lockfile()),
                "{shell}: {out}"
            );
            let expected = if there { 0o755 } else { 0o700 };
            assert_eq!(mode(&run), expected, "{shell} {typed}");
        }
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
            let login_probe = format!(
                "-k 1 5 {} -lc echo; printf smithagents_path=; printenv PATH",
                m.path("login-sh").display()
            );
            assert_eq!(
                m.calls("timeout"),
                [
                    "-k 1 3 true".to_owned(),
                    login_probe,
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

/// A login shell that is slow but alive (a busy machine, a heavy
/// profile) still gives its profile's `PATH`: the product's probe is
/// bounded at 5 s, and the fake machine's `timeout` gives the login
/// shell's probe, and only it, a longer real allowance, so a loaded
/// machine does not fail a test that proves what the probe reads. The
/// shell here sleeps 6 s, longer than the product's 5 s, while the
/// machine is idle.
#[test]
fn the_fake_machine_lets_a_login_shell_slower_than_5_s_give_its_profile_path() {
    let profile_path = "/path/to/profile/bin:/usr/bin:/bin";
    let m = Machine::new("/bin/sh");
    let home = m.daemon_home();
    m.login_shell(&format!(
        "if [ \"$1\" = -lc ]; then shift; /bin/sleep 6; PATH={profile_path}; export PATH; \
         exec /bin/sh -c \"$@\"; fi\n\
         exec /bin/sh \"$@\""
    ));
    m.stand_in(&home);
    m.this_process_is_the_daemon_of(&home);
    m.systemd(Some(true), true);
    let out = m.start("~/.smithagents", "");
    assert!(out.starts_with("started=1\n"), "{out}");
    assert_eq!(m.started_path(&home), profile_path);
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
    // busy machine: still under the start's own 30 s, so a question
    // that was not cut is caught.
    let limit = std::time::Duration::from_secs(4 + 20);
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
                    let login_probe = format!(
                        "-k 1 5 {} -lc echo; printf smithagents_path=; printenv PATH",
                        m.path("login-sh").display()
                    );
                    let question = format!("-k 1 3 busctl {}", m.linger_question());
                    let probed = format!(
                        "-k 1 3 {} {probe}",
                        m.path("bin").join("systemd-run").display()
                    );
                    let (timeout, systemd_run) = match name {
                        "busctl hangs" => (vec![check, login_probe, question], Vec::new()),
                        "the probe hangs" => {
                            (vec![check, login_probe, question, probed], vec![probe])
                        }
                        "no timeout" => (Vec::new(), Vec::new()),
                        // timeout check + login PATH probe when timeout -k works.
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
                        // The question that hung did run: nothing left
                        // of it below is not nothing looked at.
                        assert!(m.path("hung.pid").exists(), "{what}");
                    }
                    // Neither the hung process nor the stand-in timeout,
                    // its watcher or their sleeps outlived the start.
                    m.assert_nothing_left(&what);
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

        // A daemon that ends at once: `start.sh` uses POSIX `$!`, so even when
        // `jobs` prints junk or nothing it still catches the exit status.
        let m = Machine::new("/bin/sh");
        m.jobs_prints(jobs);
        m.instant_sleep();
        m.program(&m.daemon_home(), "exit 7");
        let out = m.start("~/.smithagents", "");
        assert!(
            matches!(
                parse_start(&out, None),
                Err(RemoteError::DidNotStart { exit: Some(7), .. })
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
        let check = at(CHECK_SCRIPT.as_str(), 3);
        let start = at(START_SCRIPT.as_str(), 3);
        let comm = proc.join(pid.to_string()).join("comm");
        let stat = proc.join(pid.to_string()).join("stat");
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
        // Its state, the third word of its stat: one that ended and was
        // not reaped (Z) is no daemon, whatever its name says; one whose
        // state cannot be read is known by its name.
        std::fs::write(&comm, "smithagentsd\n").unwrap();
        for (state, running) in [
            (format!("{pid} (smithagentsd) S 1 1 1 0 -1"), true),
            (format!("{pid} (smithagentsd) R 1 1 1 0 -1"), true),
            (format!("{pid} (smithagentsd) Z 1 1 1 0 -1"), false),
            (format!("{pid} (smithagentsd) Z"), false),
            (String::new(), true),
        ] {
            std::fs::write(&stat, &state).unwrap();
            let out = m.run_text(&check, &["~/.smithagents"]);
            let found = parse_check(&out).unwrap().running;
            assert_eq!(found.is_some(), running, "{shell} {state:?}: {out}");
        }
        std::fs::remove_file(&stat).unwrap();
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

/// Each new script under every `sh` of [`shells()`], on the fake
/// machine, with stand-in daemons that are processes of their own: the
/// copy, the log, all four in a home with shell characters, the
/// activation (with a `bin` there and without) and the stop, each in a
/// home of its own. Each shell runs on a thread of its own: the stops
/// mostly wait. A program unpacked by a copy is a new file,
/// which macOS looks at the first time it runs, so few copies here run
/// one; the daemons the stops and activations start are links to one
/// file run once already ([`Machine::place_stand_in`]).
#[test]
fn copy_activate_stop_and_log_read_the_same_in_every_shell() {
    std::thread::scope(|threads| {
        for shell in shells() {
            std::thread::Builder::new()
                .name(shell.to_owned())
                .spawn_scoped(threads, move || {
                    let m = Machine::new(shell);
                    m.ps_knows_the_daemons();
                    copies(&m);
                    logs(&m);
                    all_in_a_strange_home(&m);
                    // The activations first, while `sleep` is the
                    // machine's own (the starts in them wait for a
                    // lockfile); then the stops whose ticks are counted,
                    // with a `sleep` that takes no time.
                    activates(&m);
                    a_first_activation(&m);
                    after_a_crash_between_the_moves(&m);
                    stops(&m);
                })
                .unwrap();
        }
    });
}

/// The mode bits of `path`.
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Marks the bundle in `folder` with `plugins/<name>`, so a test can
/// tell which bundle is where: a file at its top level beside the
/// daemon would make it a folder that is not SmithAgents' own.
fn mark(folder: &Path, name: &str) {
    std::fs::create_dir_all(folder.join("plugins")).unwrap();
    std::fs::write(folder.join("plugins").join(name), "").unwrap();
}

/// Whether the bundle in `folder` has the mark `name` ([`mark`]).
fn marked(folder: &Path, name: &str) -> bool {
    folder.join("plugins").join(name).exists()
}

/// A tar stream with the folder `plugins/` alone: no daemon in it.
fn stream_without_a_daemon() -> Vec<u8> {
    let mut header = tar::Header::new_ustar();
    header.set_path("plugins/").unwrap();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_mode(0o700);
    header.set_size(0);
    header.set_cksum();
    let mut stream = header.as_bytes().to_vec();
    stream.extend([0u8; 1024]);
    stream
}

/// Where each entry of a tar `stream` ends: its header, its data and
/// the data's padding to a whole block. A stream cut at one of these
/// is cut between two entries.
fn entry_ends(stream: &[u8]) -> Vec<usize> {
    let (mut ends, mut at) = (Vec::new(), 0);
    while at + 512 <= stream.len() && stream[at..at + 512].iter().any(|b| *b != 0) {
        let field = std::str::from_utf8(&stream[at + 124..at + 136]).unwrap();
        let size = u64::from_str_radix(field.trim_matches(['\0', ' ']), 8).unwrap();
        at += 512 + usize::try_from(size.div_ceil(512) * 512).unwrap();
        ends.push(at);
    }
    ends
}

/// How many entries `stream` holds, as the copy is told it.
fn entries(stream: &[u8]) -> String {
    entry_ends(stream).len().to_string()
}

/// `left/plugins/stuck/file`, in a folder no one may write in (0500),
/// so that a copy cannot remove `left` (a folder that is SmithAgents'
/// own, as an earlier copy leaves one), while `copy` runs: what it
/// answered. The folder is made writable again before this returns,
/// also when it panics, before the machine's scratch folder goes. None
/// (and nothing run) where the file system lets this user write in it
/// anyway (root).
fn with_an_earlier_copy_stuck(left: &Path, copy: impl FnOnce() -> String) -> Option<String> {
    struct Restore<'a>(&'a Path);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o700));
        }
    }
    let stuck = left.join("plugins").join("stuck");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("file"), "").unwrap();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o500)).unwrap();
    let _restore = Restore(&stuck);
    let probe = stuck.join("probe");
    if std::fs::write(&probe, "").is_ok() {
        std::fs::remove_file(&probe).unwrap();
        eprintln!("skipped an earlier copy that stays: this user can write in a 0500 folder");
        return None;
    }
    Some(copy())
}

fn copies(m: &Machine) {
    let shell = m.shell;
    let home = m.home().join("copies");
    let (new, part) = (home.join("bin.new"), home.join("bin.part"));
    let good = m.bundle_stream("good", STAND_IN_LINE);
    let all = entries(&good);
    assert_eq!(all, "5", "{shell}");
    let copy = |args: &[&str], input: &[u8]| m.run_fed(COPY_SCRIPT, args, input);
    let needed = smithagents_core::daemon::DaemonVersion {
        version: "0.1.0".into(),
        protocol: 2,
        schema_hash: None,
    };
    let folder = Path::new("/path/to/bundle");

    // Into a home that is not there yet: made, the daemon's alone, and
    // bin.new is the whole stream, unpacked and checked.
    assert!(!home.exists(), "{shell}");
    assert_eq!(
        copy(&["~/copies", STAND_IN_LINE, &all], &good),
        "copied=1\n",
        "{shell}"
    );
    assert_eq!(mode(&home), 0o700, "{shell}");
    assert_eq!(mode(&new), 0o700, "{shell}");
    for (file, expected) in [
        ("smithagentsd", 0o700),
        ("plugins", 0o700),
        ("plugins/a", 0o700),
        ("plugins/a/lib.so", 0o700),
        ("plugins/a/plugin.toml", 0o600),
    ] {
        assert_eq!(mode(&new.join(file)), expected, "{shell} {file}");
    }
    assert!(!part.exists() && !home.join("bin").exists(), "{shell}");

    // From here a daemon runs from `bin`: no copy touches it.
    m.own_stand_in(&home, OnTerm::Ends);
    m.start("~/copies", "");
    let pid = m.started_pid(&home);
    let old = std::fs::read(home.join("bin").join("smithagentsd")).unwrap();
    let untouched = |what: &str| {
        assert_eq!(
            std::fs::read(home.join("bin").join("smithagentsd")).unwrap(),
            old,
            "{shell} {what}"
        );
        assert!(alive(&pid), "{shell} {what}");
        assert!(!new.exists() && !part.exists(), "{shell} {what}");
    };

    // A stream cut between two entries, as a dropped connection or a
    // call killed on this side ends it there: tar takes it whole, the
    // count does not. What a copy cut short left (a bin.part, a
    // bin.new) is removed before anything else.
    let ends = entry_ends(&good);
    for (what, stream) in [
        ("cut after the daemon", &good[..ends[0]]),
        ("cut after plugins/", &good[..ends[1]]),
    ] {
        for left in [&new, &part] {
            std::fs::create_dir_all(left.join("plugins").join("left")).unwrap();
        }
        let out = copy(&["~/copies", STAND_IN_LINE, &all], stream);
        assert_eq!(
            out, "copied=0\nfailed=the copy was cut short\n",
            "{shell} {what}"
        );
        untouched(what);
    }
    // Cut inside an entry, tar fails: its first line, the reason, not
    // the trailer after it ("Error exit delayed from previous errors",
    // "Exiting with failure status").
    // (bsdtar's reason here names the entry: "smithagentsd: Truncated
    // tar archive".)
    let out = copy(&["~/copies", STAND_IN_LINE, &all], &good[..512 + 10]);
    assert!(
        out.starts_with("copied=0\nfailed=") && out.len() > 20,
        "{shell}: {out}"
    );
    for trailer in [
        "delayed from previous errors",
        "with failure status",
        "not recoverable",
    ] {
        assert!(!out.contains(trailer), "{shell}: {out}");
    }
    untouched("cut inside the daemon");
    // An empty stream: whatever its tar says of it, nothing is kept.
    let out = copy(&["~/copies", STAND_IN_LINE, &all], b"");
    assert!(out.starts_with("copied=0\nfailed="), "{shell}: {out}");
    untouched("an empty stream");
    // More entries than it was told of: refused as well.
    let out = copy(&["~/copies", STAND_IN_LINE, "4"], &good);
    assert_eq!(out, "copied=0\nfailed=the copy was cut short\n", "{shell}");
    untouched("more entries");
    // An earlier copy that cannot be removed (a folder in it that
    // cannot be emptied): the copy fails before it unpacks anything,
    // rather than moving its own into that one.
    for left in [&new, &part] {
        if let Some(out) =
            with_an_earlier_copy_stuck(left, || copy(&["~/copies", STAND_IN_LINE, &all], &good))
        {
            assert_eq!(
                out, "copied=0\nfailed=an earlier copy could not be removed there\n",
                "{shell} {left:?}"
            );
            for dir in [&new, &part] {
                let names: Vec<_> = std::fs::read_dir(dir)
                    .map(|list| list.map(|e| e.unwrap().file_name()).collect())
                    .unwrap_or_default();
                let expected: &[&str] = if dir == left { &["plugins"] } else { &[] };
                assert_eq!(names, expected, "{shell} {left:?}: {dir:?}");
            }
            assert_eq!(
                std::fs::read(home.join("bin").join("smithagentsd")).unwrap(),
                old,
                "{shell}"
            );
            assert!(alive(&pid), "{shell}");
        }
        std::fs::remove_dir_all(left).unwrap();
    }
    // A count that is not a number: refused before anything is made.
    for count in ["", "5x", "-5", "5 ", "a[$(touch pwned)]"] {
        let out = copy(&["~/never", STAND_IN_LINE, count], &good);
        assert_eq!(
            out, "copied=0\nfailed=the number of entries sent is not a number\n",
            "{shell} {count:?}"
        );
        assert!(!m.home().join("never").exists(), "{shell} {count:?}");
    }

    // Not a tar stream: tar's first line, its reason (not a trailer).
    let out = copy(
        &["~/copies", STAND_IN_LINE, &all],
        b"not a tar stream at all\n",
    );
    let Err(RemoteError::CopyFailed { last_line }) = parse_copy(&out, folder, &needed) else {
        panic!("{shell}: {out}");
    };
    assert!(out.starts_with("copied=0\nfailed=tar"), "{shell}: {out}");
    for trailer in [
        "delayed from previous errors",
        "Exiting with failure status",
    ] {
        assert!(!last_line.contains(trailer), "{shell}: {out}");
    }
    untouched("a stream that is not one");

    // Another build: removed there, and what it printed is said.
    let other = m.bundle_stream("other", "smithagentsd 0.1.0 protocol 99");
    let out = copy(&["~/copies", STAND_IN_LINE, &entries(&other)], &other);
    assert_eq!(
        out, "copied=0\ngot=smithagentsd 0.1.0 protocol 99\n",
        "{shell}"
    );
    untouched("another build");
    // No daemon in what was sent: nothing to say.
    let none = stream_without_a_daemon();
    let out = copy(&["~/copies", STAND_IN_LINE, &entries(&none)], &none);
    assert_eq!(out, "copied=0\ngot=\n", "{shell}");
    assert_eq!(
        parse_copy(&out, folder, &needed),
        Err(RemoteError::WrongBundle {
            folder: folder.to_path_buf(),
            got: None,
            needed: needed.clone()
        }),
        "{shell}"
    );
    untouched("no daemon sent");
    // No line to match: an empty answer is never the one needed.
    let out = copy(&["~/copies", "", &entries(&none)], &none);
    assert_eq!(out, "copied=0\ngot=\n", "{shell}");
    untouched("no line to match");

    // A whole stream, with a daemon running: copied, and `bin` as it was.
    assert_eq!(
        copy(&["~/copies", STAND_IN_LINE, &all], &good),
        "copied=1\n",
        "{shell}"
    );
    assert!(
        new.join("plugins/a/plugin.toml").exists() && !part.exists(),
        "{shell}"
    );
    assert!(alive(&pid), "{shell}");
    assert_eq!(m.run(STOP_SCRIPT, &["~/copies"]), "stopped=1\n", "{shell}");

    // A home that is not absolute there, or cannot be made.
    let out = copy(&["relative/home", STAND_IN_LINE, &all], &good);
    assert_eq!(
        out, "copied=0\nfailed=the folder is not an absolute path there\n",
        "{shell}"
    );
    assert!(!m.home().join("relative").exists(), "{shell}");
    std::fs::write(m.home().join("blocked"), "").unwrap();
    let out = copy(&["~/blocked/sa", STAND_IN_LINE, &all], &good);
    assert!(
        out.starts_with("copied=0\nfailed=mkdir: "),
        "{shell}: {out}"
    );
    assert!(out.contains("blocked"), "{shell}: {out}");
    assert_eq!(
        pwned_files(m.scratch.path()),
        Vec::<String>::new(),
        "{shell}"
    );
}

fn logs(m: &Machine) {
    let shell = m.shell;
    let run = m.home().join("logs").join("run");
    let log = || m.run(LOG_SCRIPT, &["~/logs"]);
    assert_eq!(log(), "log_bytes=0\nlog_begin=1\n", "{shell}");

    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(run.join("daemon.log.1"), "old\n").unwrap();
    let text: String = (1..=250).map(|n| format!("line {n}\n")).collect();
    std::fs::write(run.join("daemon.log"), &text).unwrap();
    let read = parse_log(&log()).unwrap();
    let expected: Vec<String> = (51..=250).map(|n| format!("line {n}")).collect();
    assert_eq!(read.lines, expected, "{shell}");
    assert_eq!(read.bytes, Some(text.len() as u64), "{shell}");

    // Of a log of 1 MiB, its last 256 KiB only, and of those the last
    // 200 lines; never the moved log. (No run of hex digits here is a
    // secret's length.)
    let line = |n: usize| format!("{n:05} {}", "x".repeat(122));
    let long: String = (0..8192).map(|n| line(n) + "\n").collect();
    std::fs::write(run.join("daemon.log"), &long).unwrap();
    let out = log();
    assert!(out.len() < 200 * 129 + 64, "{shell}: {} bytes", out.len());
    let read = parse_log(&out).unwrap();
    let expected: Vec<String> = (7992..8192).map(line).collect();
    assert_eq!(read.lines, expected, "{shell}");
    assert_eq!(read.bytes, Some(long.len() as u64), "{shell}");
    assert!(!out.contains("old"), "{shell}");
    // 300 KiB of a line without a break: its last 256 KiB.
    std::fs::write(run.join("daemon.log"), "x".repeat(300 * 1024)).unwrap();
    let out = log();
    assert!(out.len() <= 262_144 + 64, "{shell}: {} bytes", out.len());

    // A log of `first`, then lines of 1400 bytes (fewer than 200 in the
    // window), `over` bytes longer than the 256 KiB window.
    let sized = |first: &str, over: usize| {
        let total = 262_144 + over;
        let mut text = first.to_owned();
        while total - text.len() > 1400 {
            text.push_str(&"y".repeat(1399));
            text.push('\n');
        }
        text.push_str(&"y".repeat(total - text.len() - 1));
        text.push('\n');
        assert_eq!(text.len(), total);
        text
    };
    // The window begins inside a run of 64 digits: its first line,
    // which it cuts, is dropped, so no digit of that run is shown.
    let digits = "9876543210".repeat(7)[..64].to_owned();
    let text = sized(&format!("start {digits}\n"), 20);
    std::fs::write(run.join("daemon.log"), &text).unwrap();
    let read = parse_log(&log()).unwrap();
    assert_eq!(read.bytes, Some(text.len() as u64), "{shell}");
    assert!(!read.lines.is_empty(), "{shell}");
    assert!(
        read.lines
            .iter()
            .all(|line| !line.contains(|c: char| c.is_ascii_digit())),
        "{shell}: {:?}",
        &read.lines[0][..read.lines[0].len().min(80)]
    );
    // A log the window holds whole keeps its first line.
    let text = sized("first line\n", 0);
    std::fs::write(run.join("daemon.log"), &text).unwrap();
    assert_eq!(parse_log(&log()).unwrap().lines[0], "first line", "{shell}");
    std::fs::write(run.join("daemon.log"), "first\nsecond\n").unwrap();
    assert_eq!(
        parse_log(&log()).unwrap().lines,
        ["first", "second"],
        "{shell}"
    );
    // A log that grew past the window after its size was first read (a
    // `wc` that says 100 bytes the first time it is asked, the truth
    // after): the cut first line is dropped all the same.
    let text = sized(&format!("start {digits}\n"), 20);
    std::fs::write(run.join("daemon.log"), &text).unwrap();
    let calls = quoted(m.path("wc.calls"));
    m.stand_in_program(
        "wc",
        &format!(
            "if [ \"$(/usr/bin/wc -l < {calls} | tr -d \" \")\" = 1 ]; then echo 100; exit 0; fi\n\
             exec /usr/bin/wc \"$@\""
        ),
    );
    let out = log();
    std::fs::remove_file(m.path("bin").join("wc")).unwrap();
    assert!(out.starts_with("log_bytes=100\n"), "{shell}");
    let read = parse_log(&out).unwrap();
    assert!(
        read.lines
            .iter()
            .all(|line| !line.contains(|c: char| c.is_ascii_digit())),
        "{shell}: {:?}",
        &read.lines[0][..read.lines[0].len().min(80)]
    );
}

/// A copy, an activation, a log and a stop in a home with shell
/// characters: each script gets it as one argument, and nothing in it
/// is run.
fn all_in_a_strange_home(m: &Machine) {
    let shell = m.shell;
    let typed = "~/-sa $(touch pwned) `touch pwned2` $HOME * d\u{e9} \"q\"";
    let home = PathBuf::from(format!("{}/{}", m.home().display(), &typed[2..]));
    let good = m.bundle_stream("strange", STAND_IN_LINE);
    assert_eq!(
        m.run_fed(COPY_SCRIPT, &[typed, STAND_IN_LINE, &entries(&good)], &good),
        "copied=1\n",
        "{shell}"
    );
    let out = m.run(ACTIVATE_SCRIPT, &[typed, ""]);
    let pid = m.started_pid(&home);
    assert_eq!(
        out,
        format!(
            "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
            lockfile_of(pid.parse().unwrap())
        ),
        "{shell}"
    );
    assert_eq!(
        m.started_args(&home),
        ["--home", home.to_str().unwrap(), "--no-idle-exit"],
        "{shell}"
    );
    std::fs::write(home.join("run").join("daemon.log"), "a line\n").unwrap();
    assert_eq!(
        m.run(LOG_SCRIPT, &[typed]),
        "log_bytes=7\nlog_begin=1\na line\n",
        "{shell}"
    );
    assert_eq!(m.run(STOP_SCRIPT, &[typed]), "stopped=1\n", "{shell}");
    assert!(!alive(&pid), "{shell}");
    assert_eq!(
        pwned_files(m.scratch.path()),
        Vec::<String>::new(),
        "{shell}"
    );
}

fn activates(m: &Machine) {
    let shell = m.shell;
    let home = m.daemon_home();
    let (bin, new, old) = (home.join("bin"), home.join("bin.new"), home.join("bin.old"));
    let activate = || m.run(ACTIVATE_SCRIPT, &["~/.smithagents", ""]);

    // Nothing copied: nothing stopped.
    m.own_stand_in(&home, OnTerm::Ends);
    m.start("~/.smithagents", "");
    let first = m.started_pid(&home);
    assert_eq!(
        activate(),
        "moved=0\nfailed=nothing was copied there\n",
        "{shell}"
    );
    assert!(alive(&first), "{shell}");

    // A copy there: the daemon stopped, the copy in bin's place, the old
    // bin gone, and the new daemon started as a start starts it.
    m.place_stand_in(&new);
    mark(&new, "second");
    let out = activate();
    let second = m.started_pid(&home);
    assert_eq!(
        out,
        format!(
            "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
            lockfile_of(second.parse().unwrap())
        ),
        "{shell}"
    );
    assert_eq!(
        parse_activate(&out, None).map(|info| info.pid.to_string()),
        Ok(second.clone())
    );
    assert!(!alive(&first), "{shell}");
    assert!(alive(&second), "{shell}");
    assert!(marked(&bin, "second"), "{shell}");
    assert!(!new.exists() && !old.exists(), "{shell}");

    // A move that fails: the old bin is put back and its daemon started
    // again.
    m.place_stand_in(&new);
    mark(&new, "third");
    m.stand_in_program(
        "mv",
        "case \"$1\" in */bin.new) echo \"mv: cannot move bin.new: Permission denied\" >&2; \
         exit 1;; esac\nexec /bin/mv \"$@\"",
    );
    let out = activate();
    let again = m.started_pid(&home);
    assert!(
        out.starts_with("stopped=1\nmoved=0\nfailed=mv: cannot move bin.new: Permission denied\n"),
        "{shell}: {out}"
    );
    assert_eq!(
        parse_activate(&out, None),
        Err(RemoteError::CopyFailed {
            last_line: "mv: cannot move bin.new: Permission denied".into()
        }),
        "{shell}"
    );
    let lock = lockfile_of(again.parse().unwrap());
    assert!(
        out.ends_with(&format!("started=1\nlock={lock}\n")),
        "{shell}"
    );
    assert!(!alive(&second), "{shell}");
    assert!(alive(&again), "{shell}");
    assert!(marked(&bin, "second") && !marked(&bin, "third"), "{shell}");
    assert!(marked(&new, "third") && !old.exists(), "{shell}");
    std::fs::remove_file(m.path("bin").join("mv")).unwrap();
    // The stop of that one is the stops' first.
}

/// An activation that ended between its two moves left no `bin` and a
/// `bin.old`: the next one puts `bin.old` back first, whatever it then
/// does.
fn after_a_crash_between_the_moves(m: &Machine) {
    let shell = m.shell;
    let home = m.home().join("crashed");
    let (bin, new, old) = (home.join("bin"), home.join("bin.new"), home.join("bin.old"));
    let activate = || m.run(ACTIVATE_SCRIPT, &["~/crashed", ""]);
    // Nothing copied: the old bundle is back in `bin`, and the refusal
    // is as before.
    m.place_stand_in(&old);
    mark(&old, "old");
    assert_eq!(
        activate(),
        "moved=0\nfailed=nothing was copied there\n",
        "{shell}"
    );
    assert!(marked(&bin, "old") && !old.exists(), "{shell}");
    // A whole copy: the new bundle in `bin`, no `bin.old` left.
    std::fs::rename(&bin, &old).unwrap();
    m.place_stand_in(&new);
    mark(&new, "new");
    let out = activate();
    let pid = m.started_pid(&home);
    assert_eq!(
        out,
        format!(
            "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
            lockfile_of(pid.parse().unwrap())
        ),
        "{shell}"
    );
    assert!(marked(&bin, "new") && !marked(&bin, "old"), "{shell}");
    assert!(!old.exists() && !new.exists(), "{shell}");
    assert_eq!(m.run(STOP_SCRIPT, &["~/crashed"]), "stopped=1\n", "{shell}");
}

/// A first install: no `bin` at all, and the listen address given.
fn a_first_activation(m: &Machine) {
    let shell = m.shell;
    let home = m.home().join("first");
    m.place_stand_in(&home.join("bin.new"));
    let out = m.run(ACTIVATE_SCRIPT, &["~/first", "127.0.0.1:0"]);
    let pid = m.started_pid(&home);
    assert_eq!(
        out,
        format!(
            "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
            lockfile_of(pid.parse().unwrap())
        ),
        "{shell}"
    );
    assert_eq!(m.started_args(&home), plan_2_arguments(&home), "{shell}");
    assert!(!home.join("bin.new").exists() && !home.join("bin.old").exists());
    assert_eq!(m.run(STOP_SCRIPT, &["~/first"]), "stopped=1\n", "{shell}");
}

fn stops(m: &Machine) {
    let shell = m.shell;
    let home = m.daemon_home();
    let stop = || m.run(STOP_SCRIPT, &["~/.smithagents"]);

    // A daemon, started as a start starts it: SIGTERM ends it, and it
    // removes its lockfile.
    let pid = m.started_pid(&home);
    assert!(alive(&pid), "{shell}");
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    assert!(!alive(&pid), "{shell}");
    assert!(!home.join("run").join("daemon.json").exists(), "{shell}");
    // Nothing runs there now.
    assert_eq!(stop(), "stopped=1\n", "{shell}");

    // A lockfile naming another program: it is sent nothing.
    let sleep = Reaped(
        Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    m.lockfile(&home, &lockfile_of(sleep.pid()));
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    assert!(
        alive(&sleep.pid().to_string()),
        "{shell}: the sleep was signalled"
    );
    drop(sleep);

    // A daemon that ended and was not reaped (state Z, which `kill -0`
    // still finds), its lockfile left naming it, as a SIGKILL leaves
    // one: nothing runs there. The check says so, and a start starts
    // the daemon of `bin` rather than answer with that lockfile.
    m.on_term(OnTerm::Ends);
    let unreaped = m.own_child(&home);
    let ended = unreaped.ended_unreaped();
    m.lockfile(&home, &lockfile_of(unreaped.pid()));
    let check = parse_check(&m.check("~/.smithagents")).unwrap();
    assert_eq!(check.running, None, "{shell}");
    let launched = m.launches(&home);
    let out = m.start("~/.smithagents", "");
    let started = m.started_pid(&home);
    assert_ne!(started, ended, "{shell}");
    assert_eq!(
        parse_start(&out, None).map(|info| info.pid.to_string()),
        Ok(started.clone()),
        "{shell}: {out}"
    );
    assert_eq!(m.launches(&home), launched + 1, "{shell}");
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    assert!(!alive(&started), "{shell}");
    drop(unreaped);

    // From here the ticks are counted, not timed.
    m.quick_sleep();

    // One that does not hear SIGTERM: SIGKILL after 15 s, then it is
    // gone.
    m.on_term(OnTerm::Ignores);
    let reaped = m.own_child_reaped(&home);
    let pid = m.started_pid(&home);
    m.ticks();
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    reaped.join().unwrap();
    assert!(!alive(&pid), "{shell}");
    let ticks = m.ticks();
    assert!(
        (76..=85).contains(&ticks.len()),
        "{shell}: {} ticks",
        ticks.len()
    );
    assert!(ticks.iter().all(|t| t == "0.2"), "{shell}: {ticks:?}");

    // Its pid is another program's by the next look: it is neither
    // waited for nor sent the SIGKILL.
    m.on_term(OnTerm::BecomesAnother);
    let other = m.own_child(&home);
    m.ticks();
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    assert!(m.ticks().len() < 75, "{shell}");
    assert!(
        alive(&other.pid().to_string()),
        "{shell}: it was sent the SIGKILL"
    );
    drop(other);

    // One that ends at its SIGTERM where nothing reaps it (a machine
    // whose first process never reaps, as a container's `sleep
    // infinity`): ended, it is in state Z, which `kill -0` still finds.
    // It is stopped at a look, long before the SIGKILL.
    m.on_term(OnTerm::Ends);
    let unreaped = m.own_child(&home);
    let pid = unreaped.pid().to_string();
    m.ticks();
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    let ticks = m.ticks();
    assert!(ticks.len() < 75, "{shell}: {} ticks", ticks.len());
    assert!(alive(&pid) && !running(&pid), "{shell}: not ended unreaped");
    // Its lockfile left naming it: the first look finds nothing running,
    // so nothing is signalled and no tick is waited.
    m.lockfile(&home, &lockfile_of(unreaped.pid()));
    assert_eq!(stop(), "stopped=1\n", "{shell}");
    assert_eq!(m.ticks(), Vec::<String>::new(), "{shell}");
    drop(unreaped);

    // One that is still there after its SIGKILL (here the machine's
    // `kill -s` sends nothing): 15 s, SIGKILL, 2 s more, then
    // stopped=0. An activation then moves nothing, and starts nothing.
    let deaf = m.own_child(&home);
    m.deaf_to_signals(true);
    let (bin, new) = (home.join("bin"), home.join("bin.new"));
    let launched = m.launches(&home);
    m.ticks();
    assert_eq!(
        m.run(ACTIVATE_SCRIPT, &["~/.smithagents", ""]),
        "stopped=0\n",
        "{shell}"
    );
    assert_eq!(m.ticks(), vec!["0.2"; 85], "{shell}");
    assert!(marked(&bin, "second") && marked(&new, "third"), "{shell}");
    assert!(!home.join("bin.old").exists(), "{shell}");
    assert_eq!(m.launches(&home), launched, "{shell}");
    assert!(running(&deaf.pid().to_string()), "{shell}");

    // The stop of one, where `sleep` refuses 0.2: each `sleep 1` is five
    // ticks.
    m.whole_seconds_only();
    m.ticks();
    assert_eq!(stop(), "stopped=0\n", "{shell}");
    assert_eq!(m.ticks(), ["0.2", "1"].repeat(17), "{shell}");
    m.deaf_to_signals(false);
    drop(deaf);
}

/// Two runs that meet on one machine and folder never nest one folder
/// inside another: a `bin.new` that another copy made after this one
/// removed the leftovers fails this copy as a leftover that stays does,
/// and a `bin` that another activation put back after this one moved
/// it away fails the move of `bin.new`, which stays where it is. Each
/// is made by a stand-in of the command just before the move (`find`,
/// which the copy's count runs; `mv`, which puts `bin` back at once).
#[test]
fn two_runs_that_meet_never_nest_one_folder_inside_another() {
    std::thread::scope(|threads| {
        for shell in shells() {
            threads.spawn(move || {
                let m = Machine::new(shell);
                m.ps_knows_the_daemons();
                m.on_term(OnTerm::Ends);

                // The copy: another copy's bin.new appears while this
                // one counts what it unpacked.
                let home = m.home().join("met");
                let (bin, new, part) = (
                    home.join("bin"),
                    home.join("bin.new"),
                    home.join("bin.part"),
                );
                m.stand_in_program(
                    "find",
                    "case \"$1\" in */bin.part) mkdir -p \"${1%.part}.new/plugins\";; esac\n\
                     exec /usr/bin/find \"$@\"",
                );
                let stream = m.bundle_stream("met-bundle", STAND_IN_LINE);
                let out = m.run_fed(
                    COPY_SCRIPT,
                    &["~/met", STAND_IN_LINE, &entries(&stream)],
                    &stream,
                );
                std::fs::remove_file(m.path("bin").join("find")).unwrap();
                assert_eq!(
                    out, "copied=0\nfailed=an earlier copy could not be removed there\n",
                    "{shell}"
                );
                assert!(!part.exists(), "{shell}");
                let names: Vec<_> = std::fs::read_dir(&new)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .collect();
                assert_eq!(names, ["plugins"], "{shell}");
                std::fs::remove_dir_all(&new).unwrap();

                // The activation: `bin` is back as soon as it was moved.
                m.place_stand_in(&bin);
                m.start("~/met", "");
                m.place_stand_in(&new);
                mark(&new, "new");
                m.stand_in_program(
                    "mv",
                    "if [ $# = 2 ] && [ \"$2\" = \"$1.old\" ]; then \
                     /bin/mv \"$1\" \"$2\" && /bin/mv \"$2\" \"$1\"; exit; fi\n\
                     exec /bin/mv \"$@\"",
                );
                let out = m.run(ACTIVATE_SCRIPT, &["~/met", ""]);
                std::fs::remove_file(m.path("bin").join("mv")).unwrap();
                assert!(
                    out.starts_with(
                        "stopped=1\nmoved=0\nfailed=the new daemon could not be put in place\n"
                    ),
                    "{shell}: {out}"
                );
                assert_eq!(
                    parse_activate(&out, None),
                    Err(RemoteError::CopyFailed {
                        last_line: "the new daemon could not be put in place".into()
                    }),
                    "{shell}"
                );
                assert!(
                    marked(&new, "new") && !bin.join("bin.new").exists(),
                    "{shell}"
                );
                assert_eq!(m.run(STOP_SCRIPT, &["~/met"]), "stopped=1\n", "{shell}");
            });
        }
    });
}

/// The copied daemon's `--version` is asked through the machine's
/// usable `timeout` (`-k 1 5`): one that never answers costs the copy 5
/// s there, reads as no version at all, and leaves no process behind.
/// The shells run side by side: it is mostly waiting.
#[test]
fn a_copied_daemon_whose_version_never_ends_is_cut_by_the_machines_timeout() {
    std::thread::scope(|threads| {
        for shell in shells() {
            threads.spawn(move || {
                let m = Machine::new(shell);
                m.timeout_stand_in();
                let stream = m.hanging_bundle_stream("hangs");
                m.warm_bin(&["sh", "ps", "timeout"]);
                warm(&m.path("login-sh"));
                let count = entries(&stream);
                let began = std::time::Instant::now();
                let out = m.run_fed(COPY_SCRIPT, &["~/copies", STAND_IN_LINE, &count], &stream);
                let took = began.elapsed();
                assert_eq!(out, "copied=0\ngot=\n", "{shell}");
                let least = std::time::Duration::from_secs(5);
                // The ceiling proves the hang was cut: the hung stand-in ends by itself after 30 s, so the
                // ceiling stays under that (25 s), and its 20 s over the bound lets a busy machine pass.
                assert!(
                    took >= least && took < std::time::Duration::from_secs(25),
                    "{shell}: {took:?}"
                );
                let part = m.home().join("copies").join("bin.part");
                assert_eq!(
                    m.calls("timeout"),
                    [
                        "-k 1 3 true".to_owned(),
                        format!("-k 1 5 {}/smithagentsd --version", part.display())
                    ],
                    "{shell}"
                );
                assert!(m.path("hung.pid").exists(), "{shell}");
                m.assert_nothing_left(shell);
                assert!(!part.exists(), "{shell}");
            });
        }
    });
}

/// Where the user lingers, activate starts the new daemon in the user
/// manager's scope, as the start does: what activate sets before the
/// start's body (the home, the listen address) is what the launch uses.
#[test]
fn activate_launches_through_the_scope_where_the_user_lingers() {
    std::thread::scope(|threads| {
        for shell in shells() {
            threads.spawn(move || {
                let m = Machine::new(shell);
                m.ps_knows_the_daemons();
                let home = m.daemon_home();
                m.place_stand_in(&home.join("bin.new"));
                m.systemd(Some(true), true);
                let out = m.run(ACTIVATE_SCRIPT, &["~/.smithagents", "127.0.0.1:0"]);
                let pid = m.started_pid(&home);
                assert_eq!(
                    out,
                    format!(
                        "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
                        lockfile_of(pid.parse().unwrap())
                    ),
                    "{shell}"
                );
                let h = home.to_str().unwrap();
                assert_eq!(
                    m.calls("systemd-run").last(),
                    Some(&format!(
                        "--user --scope --quiet -- nohup {h}/bin/smithagentsd --home {h} \
                         --no-idle-exit --listen 127.0.0.1:0"
                    )),
                    "{shell}"
                );
                assert_eq!(m.systemd_run_pid(), Some(pid), "{shell}");
                assert_eq!(m.started_args(&home), plan_2_arguments(&home), "{shell}");
            });
        }
    });
}

/// `path` and, when it is a folder (not a link), everything under it,
/// in order, each with what it is and holds: a file's mode and bytes, a
/// folder's mode, a link's target (a link is not followed). What a test
/// compares to show that nothing there was touched.
fn contents(path: &Path) -> Vec<(PathBuf, String)> {
    let meta = std::fs::symlink_metadata(path).unwrap();
    let mode = meta.mode() & 0o7777;
    let mut found = Vec::new();
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path).unwrap();
        found.push((path.to_path_buf(), format!("link to {}", target.display())));
    } else if meta.is_dir() {
        found.push((path.to_path_buf(), format!("folder {mode:o}")));
        let mut names: Vec<PathBuf> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        names.sort();
        for name in names {
            found.extend(contents(&name));
        }
    } else {
        let bytes = std::fs::read(path).unwrap();
        found.push((path.to_path_buf(), format!("file {mode:o} {bytes:?}")));
    }
    found
}

/// The line a copy or an activation that refused to touch `folder`
/// fails with.
fn left_as_it_is(folder: &str) -> RemoteError {
    RemoteError::CopyFailed {
        last_line: format!(
            "the folder {folder} there is not a SmithAgents daemon's, and was left as it is"
        ),
    }
}

/// What `bin` in the daemon's folder holds, in
/// [`a_bin_that_is_not_smithagents_own_is_never_touched`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinHolds {
    /// Programs and files of the owner's own, and no daemon.
    OtherFiles,
    /// The daemon's program and another program: an owner who put the
    /// daemon on their `PATH` by hand, in a folder they share.
    TheDaemonAndAnother,
    /// It is a link, to a folder holding the daemon's program.
    ALink,
    /// Nothing: a folder that is SmithAgents' own.
    Nothing,
    /// `.hidden` alone (R4): a bin of hidden files is never read as empty.
    OnlyHidden,
    /// The daemon's program, `plugins/` and `.DS_Store` (R4, R6).
    TheDaemonPluginsAndHidden,
    /// A file named `plugins`, and nothing else (R3).
    AFileNamedPlugins,
    /// A folder named `smithagentsd`, holding the daemon's program (R3).
    AFolderNamedTheDaemon,
    /// A link named `smithagentsd`, to the daemon's program elsewhere (R3).
    ALinkNamedTheDaemon,
    /// The daemon's program, and a link named `plugins` to a folder elsewhere (R3, R6).
    ALinkNamedPlugins,
    /// The daemon's program and six files of the owner's (R6: five names, and the count).
    TheDaemonAndSixOthers,
    /// The daemon's program and `plugins/`, with a stand-in `ls` that fails for this folder (R3).
    AnUnlistableBin,
    /// The daemon's program and `plugins/` holding a file, which a stand-in `df` says is on
    /// another file system than `bin`: a folder mounted there.
    PluginsOnAnotherFileSystem,
    /// The daemon's program and `plugins/`, with a stand-in `ls` that lists one entry more
    /// than this folder holds: an entry the shell's patterns did not see.
    ListedWithOneMore,
    /// The daemon's program and `plugins/` holding a file, a folder of the same file system
    /// bound there, as the coordinator's real run had it: `df` and `stat` see one file
    /// system, and the stand-in mount table names the mount point.
    PluginsBoundThere,
}

impl BinHolds {
    const ALL: [BinHolds; 15] = [
        BinHolds::OtherFiles,
        BinHolds::TheDaemonAndAnother,
        BinHolds::ALink,
        BinHolds::Nothing,
        BinHolds::OnlyHidden,
        BinHolds::TheDaemonPluginsAndHidden,
        BinHolds::AFileNamedPlugins,
        BinHolds::AFolderNamedTheDaemon,
        BinHolds::ALinkNamedTheDaemon,
        BinHolds::ALinkNamedPlugins,
        BinHolds::TheDaemonAndSixOthers,
        BinHolds::AnUnlistableBin,
        BinHolds::PluginsOnAnotherFileSystem,
        BinHolds::ListedWithOneMore,
        BinHolds::PluginsBoundThere,
    ];

    /// `bin/smithagentsd` runs the daemon's program (itself, or a link
    /// to it): the daemon of this home is started from there.
    fn runs_the_daemon(self) -> bool {
        matches!(
            self,
            BinHolds::TheDaemonAndAnother
                | BinHolds::ALink
                | BinHolds::TheDaemonPluginsAndHidden
                | BinHolds::ALinkNamedTheDaemon
                | BinHolds::ALinkNamedPlugins
                | BinHolds::TheDaemonAndSixOthers
                | BinHolds::AnUnlistableBin
                | BinHolds::PluginsOnAnotherFileSystem
                | BinHolds::ListedWithOneMore
                | BinHolds::PluginsBoundThere
        )
    }

    /// `bin`, or an entry of it, is a link to the folder `elsewhere`,
    /// whose files must stay as they are too.
    fn links_elsewhere(self) -> bool {
        matches!(
            self,
            BinHolds::ALink | BinHolds::ALinkNamedTheDaemon | BinHolds::ALinkNamedPlugins
        )
    }
}

/// The six files of the owner's in [`BinHolds::TheDaemonAndSixOthers`].
const SIX_OTHERS: [&str; 6] = ["one", "two", "three", "four", "five", "six"];

/// The error a copy stops at for a `bin` holding the daemon's program
/// and `names` of `count` entries that are not SmithAgents' own.
fn stray(names: &[&str], count: u64) -> RemoteError {
    RemoteError::StrayInBin {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
        count,
    }
}

/// A `bin` in the daemon's folder that is not SmithAgents' own (the
/// folder the owner chose keeps programs of their own in its `bin`, a
/// hidden file is there, an entry has SmithAgents' name and another
/// kind, something is mounted in it, or the folder cannot be listed) is
/// never touched (each script given the mount table, `$3` or `$4`, that
/// a bound folder is listed in): the machine
/// check reads it, `install_stops` stops a reinstall at it (naming the
/// entries where the daemon's program is there), the copy refuses
/// before it makes or removes anything, and an activation with a whole
/// `bin.new` there refuses before it stops anything. Every file of that
/// `bin` stays as it was, and the daemon that runs there runs on, with
/// nothing started. An empty `bin` is SmithAgents' own (nothing is
/// lost): installed over. So are the leftovers `bin.part`, `bin.new`
/// and `bin.old`. Each shell on a thread of its own.
#[test]
fn a_bin_that_is_not_smithagents_own_is_never_touched() {
    std::thread::scope(|threads| {
        for shell in shells() {
            std::thread::Builder::new()
                .name(shell.to_owned())
                .spawn_scoped(threads, move || {
                    let m = Machine::new(shell);
                    m.ps_knows_the_daemons();
                    m.on_term(OnTerm::Ends);
                    for holds in BinHolds::ALL {
                        a_bin_that_holds(&m, holds);
                    }
                    foreign_leftovers(&m);
                })
                .unwrap();
        }
    });
}

fn a_bin_that_holds(m: &Machine, holds: BinHolds) {
    let shell = m.shell;
    let what = format!("{shell} {holds:?}");
    let name = format!("{holds:?}").to_lowercase();
    let typed = format!("~/{name}");
    let home = m.home().join(&name);
    let (bin, new) = (home.join("bin"), home.join("bin.new"));
    std::fs::create_dir_all(&home).unwrap();
    let elsewhere = m.path(&format!("{name}-elsewhere"));
    // The mount table each script is given: there only for the folder
    // bound there.
    let table = m.path("mountinfo");
    let table = table.to_str().unwrap();
    match holds {
        BinHolds::OtherFiles => {
            std::fs::create_dir(&bin).unwrap();
            script(&bin.join("tool"), "echo tool");
            std::fs::write(bin.join("README"), "the owner's\n").unwrap();
        }
        BinHolds::TheDaemonAndAnother => {
            m.place_stand_in(&bin);
            script(&bin.join("tool"), "echo tool");
        }
        BinHolds::ALink => {
            m.place_stand_in(&elsewhere);
            std::os::unix::fs::symlink(&elsewhere, &bin).unwrap();
        }
        BinHolds::Nothing => std::fs::create_dir(&bin).unwrap(),
        BinHolds::OnlyHidden => {
            std::fs::create_dir(&bin).unwrap();
            std::fs::write(bin.join(".hidden"), "the owner's\n").unwrap();
        }
        BinHolds::TheDaemonPluginsAndHidden => {
            m.place_stand_in(&bin);
            std::fs::create_dir(bin.join("plugins")).unwrap();
            std::fs::write(bin.join(".DS_Store"), "the owner's\n").unwrap();
        }
        BinHolds::AFileNamedPlugins => {
            std::fs::create_dir(&bin).unwrap();
            std::fs::write(bin.join("plugins"), "the owner's\n").unwrap();
        }
        BinHolds::AFolderNamedTheDaemon => m.place_stand_in(&bin.join("smithagentsd")),
        BinHolds::ALinkNamedTheDaemon => {
            m.place_stand_in(&elsewhere);
            std::fs::create_dir(&bin).unwrap();
            std::os::unix::fs::symlink(elsewhere.join("smithagentsd"), bin.join("smithagentsd"))
                .unwrap();
        }
        BinHolds::ALinkNamedPlugins => {
            m.place_stand_in(&bin);
            std::fs::create_dir(&elsewhere).unwrap();
            std::fs::write(elsewhere.join("notes"), "the owner's\n").unwrap();
            std::os::unix::fs::symlink(&elsewhere, bin.join("plugins")).unwrap();
        }
        BinHolds::TheDaemonAndSixOthers => {
            m.place_stand_in(&bin);
            for other in SIX_OTHERS {
                std::fs::write(bin.join(other), "the owner's\n").unwrap();
            }
        }
        BinHolds::AnUnlistableBin => {
            m.place_stand_in(&bin);
            std::fs::create_dir(bin.join("plugins")).unwrap();
            // As an ACL or a network share would: the mode says it can
            // be listed, and a listing fails.
            m.stand_in_program(
                "ls",
                &format!(
                    "if [ $# = 2 ] && [ \"$1\" = -A ] && [ \"$2\" = {} ]; then \
                     echo \"ls: bin: Operation not permitted\" >&2; exit 1; fi\n\
                     exec /bin/ls \"$@\"",
                    quoted(&bin)
                ),
            );
        }
        BinHolds::PluginsOnAnotherFileSystem => {
            m.place_stand_in(&bin);
            std::fs::create_dir(bin.join("plugins")).unwrap();
            std::fs::write(bin.join("plugins").join("notes"), "mounted there\n").unwrap();
            m.df_lines(
                "/dev/disk1 102400000 40000000 48828125 41% /",
                "/dev/disk2 102400000 40000000 48828125 41% /mnt/plugins",
                false,
            );
        }
        BinHolds::ListedWithOneMore => {
            m.place_stand_in(&bin);
            std::fs::create_dir(bin.join("plugins")).unwrap();
            m.stand_in_program(
                "ls",
                &format!(
                    "if [ $# = 2 ] && [ \"$1\" = -A ] && [ \"$2\" = {} ]; then \
                     /bin/ls -A \"$2\"; echo unseen; exit 0; fi\n\
                     exec /bin/ls \"$@\"",
                    quoted(&bin)
                ),
            );
        }
        BinHolds::PluginsBoundThere => {
            m.place_stand_in(&bin);
            std::fs::create_dir(bin.join("plugins")).unwrap();
            std::fs::write(bin.join("plugins").join("notes"), "bound there\n").unwrap();
            let real = std::fs::canonicalize(&bin).unwrap();
            mount_table(
                Path::new(table),
                &["/".to_owned(), mangled(&real.join("plugins"), false)],
            );
        }
    }
    // A daemon of this home runs: started from `bin` where it holds
    // one, else a stand-in of another folder given this home.
    let child = if holds.runs_the_daemon() {
        let out = m.start(&typed, "");
        assert!(parse_start(&out, None).is_ok(), "{what}: {out}");
        None
    } else {
        m.place_stand_in(&elsewhere);
        Some(m.own_child_of(&elsewhere.join("smithagentsd"), &home))
    };
    let lock = std::fs::read_to_string(home.join("run").join("daemon.json")).unwrap();
    let pid = serde_json::from_str::<DaemonInfo>(&lock)
        .unwrap()
        .pid
        .to_string();
    assert!(running(&pid), "{what}");
    let before: Vec<_> = contents(&bin)
        .into_iter()
        .chain(if holds.links_elsewhere() {
            contents(&elsewhere)
        } else {
            Vec::new()
        })
        .collect();
    let launched = m.launches(&home);
    let ours = holds == BinHolds::Nothing;

    // What the machine check reads: what is not SmithAgents' own is
    // named only where `bin` is a real folder that could be listed.
    let (check, machine) = parse_machine(&m.run(MACHINE_SCRIPT, &[&typed, "", table])).unwrap();
    let reading = if ours {
        BinFolder::Ours
    } else {
        BinFolder::NotOurs
    };
    assert_eq!(machine.bin, Some(reading), "{what}");
    let listed = !ours
        && !matches!(
            holds,
            BinHolds::ALink
                | BinHolds::AnUnlistableBin
                | BinHolds::ListedWithOneMore
                | BinHolds::PluginsOnAnotherFileSystem
                | BinHolds::PluginsBoundThere
        );
    assert_eq!(machine.bin_others.is_some(), listed, "{what}");

    // What stops a reinstall (which always copies) there.
    // (`daemons` is `ps`'s list of the stand-ins started.)
    let daemons = m.path("daemons-here");
    m.place_stand_in(&daemons.join(format!("{}-{}", check.os, check.arch)));
    let roots = BundleRoots {
        own: None,
        daemons_dir: daemons,
    };
    let needed = smithagents_core::daemon::DaemonVersion {
        version: "0.1.0".into(),
        protocol: 2,
        schema_hash: None,
    };
    let full = MachineCheck {
        check,
        machine,
        tools: Ok(Tools::default()),
        own_connection: Ok(()),
    };
    let stops = install_stops(&full, InstallKind::Reinstall, &roots, &needed);
    let expected = match holds {
        BinHolds::Nothing => vec![],
        BinHolds::TheDaemonAndAnother => vec![stray(&["tool"], 1)],
        BinHolds::TheDaemonPluginsAndHidden => vec![stray(&[".DS_Store"], 1)],
        BinHolds::ALinkNamedPlugins => vec![stray(&["plugins"], 1)],
        // Five of the six, in the order that shell lists them.
        BinHolds::TheDaemonAndSixOthers => {
            let named = match stops.as_slice() {
                [RemoteError::StrayInBin { names, count: 6 }] => names.clone(),
                _ => panic!("{what}: {stops:?}"),
            };
            let mut distinct = named.clone();
            distinct.sort();
            distinct.dedup();
            assert_eq!(distinct.len(), 5, "{what}: {named:?}");
            assert!(
                named.iter().all(|name| SIX_OTHERS.contains(&name.as_str())),
                "{what}: {named:?}"
            );
            vec![RemoteError::StrayInBin {
                names: named,
                count: 6,
            }]
        }
        BinHolds::OtherFiles
        | BinHolds::ALink
        | BinHolds::OnlyHidden
        | BinHolds::AFileNamedPlugins
        | BinHolds::AFolderNamedTheDaemon
        | BinHolds::ALinkNamedTheDaemon
        | BinHolds::AnUnlistableBin
        | BinHolds::ListedWithOneMore
        | BinHolds::PluginsOnAnotherFileSystem
        | BinHolds::PluginsBoundThere => vec![RemoteError::ForeignBin],
    };
    assert_eq!(stops, expected, "{what}");

    // The copy.
    let stream = m.bundle_stream(&format!("{name}-bundle"), STAND_IN_LINE);
    let out = m.run_fed(
        COPY_SCRIPT,
        &[&typed, STAND_IN_LINE, &entries(&stream), table],
        &stream,
    );
    if ours {
        assert_eq!(out, "copied=1\n", "{what}");
    } else {
        assert_eq!(out, "copied=0\nnot_ours=bin\n", "{what}");
        assert_eq!(
            parse_copy(&out, Path::new("/path/to/bundle"), &needed),
            Err(left_as_it_is("bin")),
            "{what}"
        );
        assert!(!new.exists() && !home.join("bin.part").exists(), "{what}");
        // A whole copy there, as an earlier run may have left one.
        m.place_stand_in(&new);
        mark(&new, "new");
    }

    // The activation.
    let out = m.run(ACTIVATE_SCRIPT, &[&typed, "", table]);
    if ours {
        let started = m.started_pid(&home);
        assert_eq!(
            out,
            format!(
                "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
                lockfile_of(started.parse().unwrap())
            ),
            "{what}"
        );
        assert!(!running(&pid) && running(&started), "{what}");
        assert!(
            bin.join("smithagentsd").exists() && marked(&bin, "a"),
            "{what}"
        );
        assert_eq!(m.run(STOP_SCRIPT, &[&typed]), "stopped=1\n", "{what}");
    } else {
        assert_eq!(out, "moved=0\nnot_ours=bin\n", "{what}");
        assert_eq!(
            parse_activate(&out, None),
            Err(left_as_it_is("bin")),
            "{what}"
        );
        // Every file of that bin as it was, the copy where it was, and
        // nothing stopped or started.
        let after: Vec<_> = contents(&bin)
            .into_iter()
            .chain(if holds.links_elsewhere() {
                contents(&elsewhere)
            } else {
                Vec::new()
            })
            .collect();
        assert_eq!(after, before, "{what}");
        assert!(
            marked(&new, "new") && !home.join("bin.old").exists(),
            "{what}"
        );
        assert!(running(&pid), "{what}");
        assert_eq!(
            std::fs::read_to_string(home.join("run").join("daemon.json")).unwrap(),
            lock,
            "{what}"
        );
        assert_eq!(m.launches(&home), launched, "{what}");
        if child.is_none() {
            assert_eq!(m.run(STOP_SCRIPT, &[&typed]), "stopped=1\n", "{what}");
        }
    }
    match holds {
        BinHolds::AnUnlistableBin | BinHolds::ListedWithOneMore => {
            std::fs::remove_file(m.path("bin").join("ls")).unwrap();
        }
        BinHolds::PluginsOnAnotherFileSystem => {
            std::fs::remove_file(m.path("bin").join("df")).unwrap();
        }
        BinHolds::PluginsBoundThere => std::fs::remove_file(table).unwrap(),
        _ => {}
    }
    drop(child);
}

/// A leftover that is not SmithAgents' own: a `bin.part` or `bin.new`
/// that is a link or holds a file of its own is not removed by a copy
/// (nor is a copy sent where such a `bin.old` is, which the activation
/// would refuse),
/// nor a `bin.new` moved, nor a `bin.old` put back or removed by an
/// activation; each refuses with its name, before it makes, stops or
/// moves anything. The copy asks the two it removes last.
fn foreign_leftovers(m: &Machine) {
    let shell = m.shell;
    let home = m.home().join("leftovers");
    let typed = "~/leftovers";
    let (bin, new, old, part) = (
        home.join("bin"),
        home.join("bin.new"),
        home.join("bin.old"),
        home.join("bin.part"),
    );
    let stream = m.bundle_stream("leftovers-bundle", STAND_IN_LINE);
    let copy = || {
        m.run_fed(
            COPY_SCRIPT,
            &[typed, STAND_IN_LINE, &entries(&stream)],
            &stream,
        )
    };
    let activate = || m.run(ACTIVATE_SCRIPT, &[typed, ""]);
    let needed = smithagents_core::daemon::DaemonVersion {
        version: "0.1.0".into(),
        protocol: 2,
        schema_hash: None,
    };
    m.place_stand_in(&bin);
    let elsewhere = m.path("leftovers-elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("notes"), "the owner's\n").unwrap();

    // The copy, before it removes what an earlier one left, and before
    // anything is sent where the activation would refuse a bin.old.
    for (left, name) in [(&part, "bin.part"), (&new, "bin.new"), (&old, "bin.old")] {
        for link in [false, true] {
            let what = format!("{shell} {name} link={link}");
            if link {
                std::os::unix::fs::symlink(&elsewhere, left).unwrap();
            } else {
                m.place_stand_in(left);
                std::fs::write(left.join("notes"), "the owner's\n").unwrap();
            }
            let before = contents(left);
            let out = copy();
            assert_eq!(out, format!("copied=0\nnot_ours={name}\n"), "{what}");
            assert_eq!(
                parse_copy(&out, Path::new("/path/to/bundle"), &needed),
                Err(left_as_it_is(name)),
                "{what}"
            );
            assert_eq!(contents(left), before, "{what}");
            if link {
                std::fs::remove_file(left).unwrap();
            } else {
                std::fs::remove_dir_all(left).unwrap();
            }
        }
    }
    // In the order asked: `bin.old` first, then the two the copy
    // removes, last, `bin.part` before `bin.new`.
    for left in [&old, &part, &new] {
        m.place_stand_in(left);
        std::fs::write(left.join("notes"), "the owner's\n").unwrap();
    }
    for (left, name) in [(&old, "bin.old"), (&part, "bin.part"), (&new, "bin.new")] {
        assert_eq!(copy(), format!("copied=0\nnot_ours={name}\n"), "{shell}");
        std::fs::remove_dir_all(left).unwrap();
    }
    assert!(contents(&elsewhere).len() == 2, "{shell}");

    // The activation: a bin.new, a bin.old that is not.
    m.start(typed, "");
    let pid = m.started_pid(&home);
    let launched = m.launches(&home);
    for (left, name) in [(&new, "bin.new"), (&old, "bin.old")] {
        let what = format!("{shell} {name}");
        m.place_stand_in(&new);
        m.place_stand_in(left);
        std::fs::write(left.join("notes"), "the owner's\n").unwrap();
        let before = (contents(&bin), contents(&new), contents(left));
        let out = activate();
        assert_eq!(out, format!("moved=0\nnot_ours={name}\n"), "{what}");
        assert_eq!(
            parse_activate(&out, None),
            Err(left_as_it_is(name)),
            "{what}"
        );
        assert_eq!(
            (contents(&bin), contents(&new), contents(left)),
            before,
            "{what}"
        );
        assert!(running(&pid), "{what}");
        assert_eq!(m.launches(&home), launched, "{what}");
        std::fs::remove_dir_all(left).unwrap();
    }
    // No bin, and a bin.old that is not SmithAgents' own: it is not put
    // back in bin's place, and the activation refuses it.
    assert_eq!(m.run(STOP_SCRIPT, &[typed]), "stopped=1\n", "{shell}");
    std::fs::rename(&bin, &old).unwrap();
    std::fs::write(old.join("notes"), "the owner's\n").unwrap();
    m.place_stand_in(&new);
    let before = contents(&old);
    let out = activate();
    assert_eq!(out, "moved=0\nnot_ours=bin.old\n", "{shell}");
    assert!(!bin.exists(), "{shell}");
    assert_eq!(contents(&old), before, "{shell}");
    assert_eq!(m.launches(&home), launched, "{shell}");
}

/// A copy that fails removes only what it made in the same run (R1):
/// after a `tar` that fails, or a move of `bin.part` to `bin.new` that
/// fails, its own `bin.part`, never a `bin.new`; after a `mkdir` that
/// fails, of the home or of `bin.part`, nothing, since what is there then
/// is not this run's. Each failure is a stand-in of the command that
/// first makes what another run would. The shells in turn, not side by
/// side: each runs programs just written (its stand-ins, the copied
/// daemon), whose first run macOS checks, and the timed tests that start
/// beside this one need their own first runs checked quickly.
#[test]
fn a_copy_that_fails_removes_only_what_it_made() {
    for shell in shells() {
        let m = Machine::new(shell);
        let stream = m.bundle_stream("failing-bundle", STAND_IN_LINE);
        let count = entries(&stream);
        let copy = |typed: &str| m.run_fed(COPY_SCRIPT, &[typed, STAND_IN_LINE, &count], &stream);
        let home = m.home().join("failing");
        let (new, part) = (home.join("bin.new"), home.join("bin.part"));
        std::fs::create_dir_all(&home).unwrap();
        let stand_in = |name: &str, body: &str| m.stand_in_program(name, body);
        let gone = |name: &str| std::fs::remove_file(m.path("bin").join(name)).unwrap();

        // (1) tar fails, once another run made a bin.new.
        stand_in(
            "tar",
            "for a in \"$@\"; do k=\"$a\"; done\n\
                     /bin/mkdir -p \"${k%.part}.new\" && : > \"${k%.part}.new/marked\"\n\
                     exit 2",
        );
        let out = copy("~/failing");
        gone("tar");
        assert_eq!(out, "copied=0\nfailed=tar exited with code 2\n", "{shell}");
        assert!(!part.exists(), "{shell}");
        assert!(new.join("marked").exists(), "{shell}");
        std::fs::remove_dir_all(&new).unwrap();

        // The move of bin.part to bin.new fails, once another
        // run made a bin.new.
        stand_in(
            "mv",
            "case \"$1\" in */bin.part) /bin/mkdir -p \"${1%.part}.new\" && \
                     : > \"${1%.part}.new/marked\"; echo \"mv: stand-in refusal\" >&2; \
                     exit 1;; esac\nexec /bin/mv \"$@\"",
        );
        let out = copy("~/failing");
        gone("mv");
        assert_eq!(out, "copied=0\nfailed=mv: stand-in refusal\n", "{shell}");
        assert!(!part.exists(), "{shell}");
        assert!(new.join("marked").exists(), "{shell}");
        std::fs::remove_dir_all(&new).unwrap();

        // (2) mkdir fails: of bin.part, once another run made
        // one; of a home not there yet, once another run made a
        // bin.part and a bin.new in it.
        stand_in(
            "mkdir",
            "for a in \"$@\"; do d=\"$a\"; done\n\
                     case \"$d\" in */bin.part) /bin/mkdir -p \"$d\" && : > \"$d/marked\"; \
                     exit 1;; */fresh) /bin/mkdir -p \"$d/bin.part\" \"$d/bin.new\" && \
                     : > \"$d/bin.part/marked\" && : > \"$d/bin.new/marked\"; exit 1;; esac\n\
                     exec /bin/mkdir \"$@\"",
        );
        let out = copy("~/failing");
        assert_eq!(
            out, "copied=0\nfailed=mkdir exited with code 1\n",
            "{shell}"
        );
        assert!(part.join("marked").exists(), "{shell}");
        let fresh = m.home().join("fresh");
        let out = copy("~/fresh");
        gone("mkdir");
        assert_eq!(
            out, "copied=0\nfailed=mkdir exited with code 1\n",
            "{shell}"
        );
        for left in ["bin.part", "bin.new"] {
            assert!(fresh.join(left).join("marked").exists(), "{shell} {left}");
        }
    }
}

/// A daemon that says it checks its own copy (`--help` names
/// `verify-copy`) and then gives no framed answer (killed, or a line that
/// is no answer) is not installed: `bin.part` is removed and nothing is
/// moved to `bin.new`. One that does not say so keeps the move, as older
/// builds do.
#[test]
fn a_copy_whose_daemon_said_it_checks_and_then_gave_no_answer_installs_nothing() {
    for shell in shells() {
        for (what, then) in [("killed", "kill -KILL $$"), ("no frame", "echo checked")] {
            let m = Machine::new(shell);
            let folder = m.path("checking-bundle");
            std::fs::create_dir_all(&folder).unwrap();
            script(
                &folder.join("smithagentsd"),
                &format!(
                    "case \"$1\" in --help) echo \"verify-copy\";; \
                     --version) printf \"%s\\n\" {};; verify-copy) {then};; esac",
                    quoted(STAND_IN_LINE)
                ),
            );
            let stream = m.stream_of(&folder);
            let count = entries(&stream);
            let out = m.run_fed(
                COPY_SCRIPT,
                &["~/.smithagents", STAND_IN_LINE, &count],
                &stream,
            );
            assert_eq!(
                out, "copied=0\nfailed=the new daemon did not finish checking its copy there\n",
                "{shell} {what}"
            );
            let home = m.daemon_home();
            assert!(!home.join("bin.part").exists(), "{shell} {what}");
            assert!(!home.join("bin.new").exists(), "{shell} {what}");
        }
    }
}

/// The copy holds an existing daemon folder to the daemon's own rule
/// before it unpacks anything: one another account owns, or whose owner
/// cannot be read, is refused with nothing made in it; one of this
/// account's is made readable by it alone (0700), then copied.
#[test]
fn the_copy_tightens_its_own_folder_and_refuses_another_accounts() {
    for shell in shells() {
        let m = Machine::new(shell);
        let stream = m.bundle_stream("bundle", STAND_IN_LINE);
        let count = entries(&stream);
        let copy = || m.run_fed(COPY_SCRIPT, &["~/shared", STAND_IN_LINE, &count], &stream);
        let home = m.home().join("shared");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
        let owner = std::fs::metadata(&home).unwrap().uid();
        // Another account's: `id -u` answers another number than its owner.
        m.stand_in_program("id", &format!("echo {}", owner + 1));
        assert_eq!(
            copy(),
            "copied=0\nfailed=the folder belongs to another account there\n",
            "{shell}"
        );
        // Whose owner cannot be told: `id` answers nothing.
        m.stand_in_program("id", "exit 1");
        assert_eq!(
            copy(),
            "copied=0\nfailed=the owner of the folder cannot be told there\n",
            "{shell}"
        );
        assert_eq!(mode(&home), 0o755, "{shell}: left as it was");
        for made in ["bin.part", "bin.new", "run"] {
            assert!(!home.join(made).exists(), "{shell} {made}");
        }
        // This account's: tightened, then copied.
        std::fs::remove_file(m.path("bin").join("id")).unwrap();
        assert_eq!(copy(), "copied=1\n", "{shell}");
        assert_eq!(mode(&home), 0o700, "{shell}");
        assert!(
            home.join("bin.new").join("smithagentsd").exists(),
            "{shell}"
        );
    }
}

/// A control lock whose pid file is empty or not a number (a holder
/// between making the file and writing its number, or one killed then)
/// is waited on for 2 s of the lock's own steps (10 of 0.2 s; a `sleep`
/// without fractions counts 1 s as 5), and only then cleared: never at
/// once. A lock whose number lives is waited on to the end. Counted in the
/// quick `sleep`'s ticks, not by a clock.
#[test]
fn a_lock_with_no_number_in_its_pid_file_is_cleared_only_after_two_seconds_of_waiting() {
    let fractions = vec!["0.2"; 10];
    let whole = vec!["0.2", "1", "0.2", "1"];
    let live = std::process::id().to_string();
    for shell in shells() {
        for (what, pid, whole_seconds) in [
            ("empty", "", false),
            ("not a number", "holder\n", false),
            ("empty, whole seconds", "", true),
        ] {
            let m = Machine::new(shell);
            m.quick_sleep();
            if whole_seconds {
                m.whole_seconds_only();
            }
            let stream = m.bundle_stream("bundle", STAND_IN_LINE);
            let count = entries(&stream);
            let lock = m.daemon_home().join("run").join("control.lock.d");
            std::fs::create_dir_all(&lock).unwrap();
            std::fs::write(lock.join("pid"), pid).unwrap();
            let out = m.run_fed(
                COPY_SCRIPT,
                &["~/.smithagents", STAND_IN_LINE, &count],
                &stream,
            );
            assert_eq!(out, "copied=1\n", "{shell} {what}");
            let wanted = if whole_seconds { &whole } else { &fractions };
            assert_eq!(&m.ticks(), wanted, "{shell} {what}");
            assert!(
                !lock.exists(),
                "{shell} {what}: the copy let go of the lock it took"
            );
        }
        // A number that lives: waited on for all 25 steps, then busy.
        let m = Machine::new(shell);
        m.quick_sleep();
        let stream = m.bundle_stream("bundle", STAND_IN_LINE);
        let count = entries(&stream);
        let lock = m.daemon_home().join("run").join("control.lock.d");
        std::fs::create_dir_all(&lock).unwrap();
        std::fs::write(lock.join("pid"), format!("{live}\n")).unwrap();
        let out = m.run_fed(
            COPY_SCRIPT,
            &["~/.smithagents", STAND_IN_LINE, &count],
            &stream,
        );
        assert_eq!(out, "operation_in_progress=1\n", "{shell}");
        assert_eq!(m.ticks(), vec!["0.2"; 25], "{shell}");
    }
}

/// An activation removes `bin.old` at its end only when it moved `bin`
/// there itself (R2): a first install, which had no `bin`, removes none,
/// and puts none back in `bin`'s place when its move fails. A stand-in
/// `mv` makes `bin.old/owners-file` just before it moves `bin.new`, as
/// another run might. With a `bin` there before, `bin.old` is this
/// run's, and is removed as built. The shells in turn, as in
/// [`a_copy_that_fails_removes_only_what_it_made`].
#[test]
fn a_first_install_removes_no_bin_old_it_did_not_move() {
    for shell in shells() {
        let m = Machine::new(shell);
        m.ps_knows_the_daemons();
        m.on_term(OnTerm::Ends);
        let home = m.home().join("first");
        let (bin, new, old) = (home.join("bin"), home.join("bin.new"), home.join("bin.old"));
        let activate = || m.run(ACTIVATE_SCRIPT, &["~/first", ""]);
        let owners = |refuse: bool| {
            let refusal = if refuse {
                "echo \"mv: stand-in refusal\" >&2; exit 1; "
            } else {
                ""
            };
            m.stand_in_program(
                "mv",
                &format!(
                    "if [ $# = 2 ] && [ \"${{1##*/}}\" = bin.new ]; then \
                             o=\"${{1%.new}}.old\"; /bin/mkdir -p \"$o\" && \
                             : > \"$o/owners-file\"; {refusal}fi\nexec /bin/mv \"$@\""
                ),
            );
        };

        // A first install: bin.old is not this run's.
        m.place_stand_in(&new);
        owners(false);
        let out = activate();
        std::fs::remove_file(m.path("bin").join("mv")).unwrap();
        let pid = m.started_pid(&home);
        assert_eq!(
            out,
            format!(
                "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
                lockfile_of(pid.parse().unwrap())
            ),
            "{shell}"
        );
        assert!(old.join("owners-file").exists(), "{shell}");
        assert!(
            bin.join("smithagentsd").is_file() && !new.exists(),
            "{shell}"
        );

        // With a bin there before: bin.old is the one this run
        // moved, and is removed.
        std::fs::remove_dir_all(&old).unwrap();
        m.place_stand_in(&new);
        mark(&new, "second");
        let out = activate();
        let second = m.started_pid(&home);
        assert_eq!(
            out,
            format!(
                "stopped=1\nmoved=1\nstarted=1\nlock={}\n",
                lockfile_of(second.parse().unwrap())
            ),
            "{shell}"
        );
        assert!(marked(&bin, "second") && !old.exists(), "{shell}");
        assert_eq!(m.run(STOP_SCRIPT, &["~/first"]), "stopped=1\n", "{shell}");

        // A first install whose move fails: the bin.old another
        // run made is not put in bin's place. (Nothing then
        // starts: a sleep that takes no time spares the wait.)
        std::fs::remove_dir_all(&bin).unwrap();
        m.place_stand_in(&new);
        owners(true);
        m.quick_sleep();
        let out = activate();
        std::fs::remove_file(m.path("bin").join("mv")).unwrap();
        assert!(
            out.starts_with("stopped=1\nmoved=0\nfailed=mv: stand-in refusal\nstarted=0\n"),
            "{shell}: {out}"
        );
        assert!(old.join("owners-file").exists() && !bin.exists(), "{shell}");
        assert!(new.join("smithagentsd").is_file(), "{shell}");
    }
}

/// The machine check names what a `bin` holds that is not SmithAgents'
/// own, after its last line until now (R6): whether the daemon's program
/// is there, how many entries in all, and up to five names, one a line.
/// A name that holds a line break is counted and not printed, whether
/// `ls -A` prints it as it is (its line breaks counted too) or on one
/// line; with the daemon's program there, the owner is told of it as one
/// more entry. No line it would print can be read as a key of its own.
/// The last line is `mounts=`. The shells in turn, as in
/// [`a_copy_that_fails_removes_only_what_it_made`].
#[test]
fn the_machine_names_what_is_not_smithagents_own() {
    for shell in shells() {
        let m = Machine::new(shell);
        // The lines after port_listening=, before the last (mounts=).
        let named = |typed: &str| {
            let out = m.run(MACHINE_SCRIPT, &[typed, ""]);
            let lines: Vec<String> = out.lines().map(str::to_owned).collect();
            let at = lines
                .iter()
                .position(|line| line.starts_with("port_listening="))
                .unwrap_or_else(|| panic!("{shell}: {out}"));
            assert!(lines.contains(&"bin=other".to_owned()), "{shell}: {out}");
            assert_eq!(lines.last().unwrap(), "mounts=known", "{shell}: {out}");
            let machine = parse_machine(&out).unwrap().1;
            (lines[at + 1..lines.len() - 1].to_vec(), machine.bin_others)
        };

        let six = m.home().join("six").join("bin");
        m.place_stand_in(&six);
        for other in SIX_OTHERS {
            std::fs::write(six.join(other), "the owner's\n").unwrap();
        }
        let (lines, others) = named("~/six");
        assert_eq!(lines[..2], ["bin_daemon=1", "bin_others=6"], "{shell}");
        let names: Vec<&str> = lines[2..]
            .iter()
            .map(|line| line.strip_prefix("bin_other=").unwrap())
            .collect();
        assert_eq!(names.len(), 5, "{shell}: {lines:?}");
        let mut distinct = names.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 5, "{shell}: {lines:?}");
        assert!(
            names.iter().all(|name| SIX_OTHERS.contains(name)),
            "{shell}"
        );
        assert_eq!(
            others,
            Some(BinOthers {
                has_daemon: true,
                names: names.iter().map(|name| (*name).to_owned()).collect(),
                count: 6
            }),
            "{shell}"
        );

        let forged = m.home().join("forged").join("bin");
        std::fs::create_dir_all(&forged).unwrap();
        std::fs::write(forged.join("forged\nbin_daemon=1"), "the owner's\n").unwrap();
        std::fs::write(forged.join("notes"), "the owner's\n").unwrap();
        // This machine's `ls -A` prints the name as it is, on two
        // lines; an `ls` that prints a character that draws nothing as
        // `?` (`ls -q`) prints it on one. Either way the lines are the
        // entries, their line breaks counted or not, and the name is
        // counted and not printed.
        for one_line in [false, true] {
            if one_line {
                m.stand_in_program(
                    "ls",
                    "if [ $# = 2 ] && [ \"$1\" = -A ]; then exec /bin/ls -A -q \"$2\"; fi\n\
                     exec /bin/ls \"$@\"",
                );
            }
            let (lines, others) = named("~/forged");
            assert_eq!(
                lines,
                ["bin_daemon=0", "bin_others=2", "bin_other=notes"],
                "{shell} {one_line}"
            );
            assert_eq!(
                others,
                Some(BinOthers {
                    has_daemon: false,
                    names: vec!["notes".into()],
                    count: 2
                }),
                "{shell} {one_line}"
            );
        }
        std::fs::remove_file(m.path("bin").join("ls")).unwrap();
        // With the daemon's program there, it is a stray entry the
        // owner is told of, counted and unnamed: "notes" and 1 more.
        m.place_stand_in(&forged);
        let (lines, _) = named("~/forged");
        assert_eq!(
            lines,
            ["bin_daemon=1", "bin_others=2", "bin_other=notes"],
            "{shell}"
        );
        let machine = parse_machine(&m.run(MACHINE_SCRIPT, &["~/forged", ""]))
            .unwrap()
            .1;
        assert_eq!(machine.bin_refusal(), Some(stray(&["notes"], 2)), "{shell}");
    }
}

/// A mount point as the mount table writes it: a blank, a tab, a line
/// break and a backslash as a backslash and three octal digits, and a
/// `#` too when `hash` (newer kernels escape it as well).
fn mangled(path: &Path, hash: bool) -> String {
    path.to_str()
        .unwrap()
        .chars()
        .map(|c| match c {
            ' ' => "\\040".to_owned(),
            '\t' => "\\011".to_owned(),
            '\n' => "\\012".to_owned(),
            '\\' => "\\134".to_owned(),
            '#' if hash => "\\043".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

/// A stand-in mount table at `at`: a line in `/proc/self/mountinfo`'s
/// form for each of `points`, each as the table writes it ([`mangled`]).
fn mount_table(at: &Path, points: &[String]) {
    let lines: String = points
        .iter()
        .enumerate()
        .map(|(i, point)| {
            format!(
                "{} 1 0:{} / {point} rw,relatime shared:{i} - tmpfs tmpfs rw\n",
                i + 20,
                i + 20
            )
        })
        .collect();
    std::fs::write(at, lines).unwrap();
}

/// What is mounted at the daemon's `bin` or anywhere below it is never
/// SmithAgents' own: the coordinator's real run had an upgrade remove a
/// bound folder's files with `bin.old`. The machine check reads a `bin`
/// holding the daemon's program and `plugins/x/`, given a stand-in mount
/// table (its `$3`):
/// - nothing mounted there (the home, `/`, and `binX` and `bin.new`
///   beside `bin`, whose paths only begin as `bin`'s does, mounted); a
///   mount at `bin/plugins`, below it, at `bin/pluginsX` (inside `bin`
///   too), at `bin` itself; each with a `#` written as it is and
///   escaped;
/// - all of it again in a home whose path holds a blank then a digit
///   (`\0401`, which `printf %b` would read as one number) and a `#`,
///   and in one whose real path holds a tab, a backslash and a line
///   break;
/// - thousands of lines, with the mount last, then without it.
///
/// Then with no table: a stand-in `df` (one device and mount point;
/// one device and another mount point, as GNU's `df` shows a bind;
/// another device), and answers it cannot read (a third line; two
/// names that share their first word; a `df` that fails), which `stat`
/// then decides; no usable `df` and a stand-in `stat` (one device;
/// two); a `df` it cannot read and no `stat`, and neither: nothing can
/// tell, which is not ours and also `mounts=unknown`. A mount, like
/// nothing that can tell, is `ForeignBin`, never an entry named for
/// the owner to remove. The shells in turn.
#[test]
fn what_is_mounted_in_the_daemons_folder_is_never_ours() {
    for shell in shells() {
        let m = Machine::new(shell);
        let table = m.path("mountinfo");
        let no_table = m.path("no-mountinfo");
        let read = |typed: &str, table: &Path, what: &str| {
            let out = m.run(MACHINE_SCRIPT, &[typed, "", table.to_str().unwrap()]);
            let (_, machine) = parse_machine(&out)
                .unwrap_or_else(|e| panic!("{shell} {typed} {what}: {e:?}: {out}"));
            (machine.bin, machine.bin_refusal(), machine.mounts_known)
        };
        let ours = (Some(BinFolder::Ours), None, true);
        let mounted = (
            Some(BinFolder::NotOurs),
            Some(RemoteError::ForeignBin),
            true,
        );
        let unknown = (
            Some(BinFolder::NotOurs),
            Some(RemoteError::ForeignBin),
            false,
        );

        // A home whose real path holds a tab, a backslash and a line
        // break, the three other characters the table escapes: a home
        // as typed cannot hold the last two, so `~/odd` is a link to it
        // (`cd -P` finds the real path).
        let odd = m.home().join("a\tb\\c\nd");
        std::fs::create_dir_all(&odd).unwrap();
        std::os::unix::fs::symlink(&odd, m.home().join("odd")).unwrap();
        for (typed, name) in [
            ("~/.smithagents", ".smithagents"),
            ("~/my 1st #home", "my 1st #home"),
            ("~/odd", "odd"),
        ] {
            let bin = m.home().join(name).join("bin");
            m.place_stand_in(&bin);
            std::fs::create_dir_all(bin.join("plugins").join("x")).unwrap();
            let real = std::fs::canonicalize(&bin).unwrap();
            let unrelated = vec![
                "/".to_owned(),
                "/proc".to_owned(),
                mangled(real.parent().unwrap(), false),
                mangled(&real.with_file_name("binX"), false),
                mangled(&real.with_file_name("bin.new"), false),
            ];
            mount_table(&table, &unrelated);
            assert_eq!(read(typed, &table, "nothing"), ours, "{shell} {typed}");
            for (what, point) in [
                ("at plugins", real.join("plugins")),
                ("below plugins", real.join("plugins").join("x")),
                ("beside plugins, in bin", real.join("pluginsX")),
                ("at bin", real.clone()),
            ] {
                for hash in [false, true] {
                    let mut points = unrelated.clone();
                    points.push(mangled(&point, hash));
                    mount_table(&table, &points);
                    assert_eq!(
                        read(typed, &table, what),
                        mounted,
                        "{shell} {typed} {what}, # escaped: {hash}"
                    );
                }
            }
        }

        let bin = m.daemon_home().join("bin");
        let real = std::fs::canonicalize(&bin).unwrap();
        let typed = "~/.smithagents";
        let mut many: Vec<String> = std::iter::once("/".to_owned())
            .chain((0..4000).map(|i| format!("/var/lib/volumes/{i}/merged")))
            .collect();
        many.push(mangled(&real.join("plugins"), false));
        mount_table(&table, &many);
        assert_eq!(read(typed, &table, "many"), mounted, "{shell}");
        many.pop();
        mount_table(&table, &many);
        assert_eq!(read(typed, &table, "many"), ours, "{shell}");

        // No table: df, then stat.
        let line =
            |device: &str, point: &str| format!("{device} 102400000 40000000 48828125 41% {point}");
        let plugins = real.join("plugins");
        let plugins = plugins.to_str().unwrap();
        assert_eq!(read(typed, &no_table, "this machine's df"), ours, "{shell}");
        m.df_lines(&line("/dev/sda1", "/"), &line("/dev/sda1", "/"), false);
        assert_eq!(read(typed, &no_table, "one df"), ours, "{shell}");
        let asked = m.calls("df");
        for folder in [bin.clone(), bin.join("plugins")] {
            assert!(
                asked.contains(&format!("-P {}", folder.display())),
                "{shell}: {asked:?}"
            );
        }
        m.df_lines(&line("/dev/sda1", "/"), &line("/dev/sda1", plugins), false);
        assert_eq!(read(typed, &no_table, "a bind"), mounted, "{shell}");
        m.df_lines(&line("/dev/sda1", "/"), &line("/dev/sdb1", plugins), false);
        assert_eq!(read(typed, &no_table, "two devices"), mounted, "{shell}");
        // Answers that cannot be read: stat (this machine's) decides.
        for (other, plugins, fails, what) in [
            (
                line("/dev/sda1", "/"),
                format!("/dev/sdb1\n{}", line("", plugins)),
                false,
                "a third line",
            ),
            (
                "my share 1000000 900000 100000 90% /mnt/a".to_owned(),
                "my other 1000000 900000 100000 90% /mnt/b".to_owned(),
                false,
                "two names with a blank",
            ),
            (
                line("/dev/sda1", "/"),
                line("/dev/sdb1", plugins),
                true,
                "a df that fails",
            ),
        ] {
            m.df_lines(&other, &plugins, fails);
            assert_eq!(read(typed, &no_table, what), ours, "{shell} {what}");
        }
        m.without_programs(&["df"]);
        m.stat_says("41", "41", "41");
        assert_eq!(read(typed, &no_table, "one device"), ours, "{shell}");
        m.stat_says("41", "41", "42");
        assert_eq!(read(typed, &no_table, "two devices"), mounted, "{shell}");
        // A df it cannot read for plugins and no stat: nothing can tell
        // for bin, so it is not ours (the home's own answer reads, so
        // the machine's mounts are known). Then neither df nor stat.
        m.without_programs(&["stat"]);
        m.df_lines(
            &line("/dev/sda1", "/"),
            &format!("/dev/sdb1\n{}", line("", plugins)),
            false,
        );
        assert_eq!(
            read(typed, &no_table, "df unread, no stat"),
            mounted,
            "{shell}"
        );
        m.without_programs(&["df", "stat"]);
        assert_eq!(read(typed, &no_table, "nothing"), unknown, "{shell}");
    }
}

/// A home with `bin` (the daemon's program and `plugins/`) and the
/// leftovers a copy and an activation look at (`bin.part`, `bin.new`
/// and `bin.old`, each holding the daemon's program), every one of
/// them SmithAgents' own by kind; and the bundle's stream of
/// [`Machine::bundle_stream`]. Each `<folder>/smithagentsd` is the
/// shared stand-in, never started here.
fn a_home_with_every_folder(m: &Machine, name: &str) -> (PathBuf, Vec<u8>) {
    let home = m.home().join(name);
    for folder in ["bin", "bin.part", "bin.new", "bin.old"] {
        m.place_stand_in(&home.join(folder));
    }
    std::fs::create_dir(home.join("bin").join("plugins")).unwrap();
    (
        home,
        m.bundle_stream(&format!("{name}-bundle"), STAND_IN_LINE),
    )
}

/// Where the mount table is there (`[ -e ]` of the path given), it
/// alone answers, and a table that cannot answer is "cannot tell",
/// never `df` or `stat`: one that is empty, one whose lines name only
/// other trees (no `/` and nothing the folder lies in), one that cannot
/// be read, and no backslash to write the path with (no `od` and no
/// `awk`). Each reads not SmithAgents' own and `mounts=unknown`, and a
/// copy and an activation there change nothing. With `od` missing,
/// `awk` gives the backslash: the table answers, both ways. A stand-in
/// `df` that names one file system and mount point for every folder
/// (as busybox's does for a folder bound there) changes none of it.
/// The shells in turn.
#[test]
fn a_mount_table_that_cannot_answer_is_cannot_tell() {
    for shell in shells() {
        let m = Machine::new(shell);
        let root = std::fs::metadata(m.scratch.path()).unwrap().uid() == 0;
        let table = m.path("mountinfo");
        let name = "every";
        let typed = "~/every";
        let (home, stream) = a_home_with_every_folder(&m, name);
        let bin = std::fs::canonicalize(home.join("bin")).unwrap();
        let read = |what: &str| {
            let out = m.run(MACHINE_SCRIPT, &[typed, "", table.to_str().unwrap()]);
            let (_, machine) =
                parse_machine(&out).unwrap_or_else(|e| panic!("{shell} {what}: {e:?}: {out}"));
            (machine.bin, machine.bin_refusal(), machine.mounts_known)
        };
        let ours = (Some(BinFolder::Ours), None, true);
        let mounted = (
            Some(BinFolder::NotOurs),
            Some(RemoteError::ForeignBin),
            true,
        );
        let unknown = (
            Some(BinFolder::NotOurs),
            Some(RemoteError::ForeignBin),
            false,
        );
        // The table names / and nothing else: it answers.
        mount_table(&table, &["/".to_owned()]);
        assert_eq!(read("/ alone"), ours, "{shell}");
        // A busybox-like df: one file system and mount point for all.
        m.df_lines(
            "/dev/sda1 102400000 40000000 48828125 41% /",
            "/dev/sda1 102400000 40000000 48828125 41% /",
            false,
        );
        mount_table(
            &table,
            &["/".to_owned(), mangled(&bin.join("plugins"), false)],
        );
        assert_eq!(read("a bind, df blind"), mounted, "{shell}");

        let before = contents(&home);
        let cannot = |what: &str| {
            assert_eq!(read(what), unknown, "{shell} {what}");
            let out = m.run_fed(
                COPY_SCRIPT,
                &[
                    typed,
                    STAND_IN_LINE,
                    &entries(&stream),
                    table.to_str().unwrap(),
                ],
                &stream,
            );
            assert_eq!(out, "copied=0\nnot_ours=bin\n", "{shell} {what}");
            let out = m.run(ACTIVATE_SCRIPT, &[typed, "", table.to_str().unwrap()]);
            assert_eq!(out, "moved=0\nnot_ours=bin\n", "{shell} {what}");
            assert_eq!(contents(&home), before, "{shell} {what}");
        };
        mount_table(&table, &[]);
        cannot("an empty table");
        mount_table(
            &table,
            &["/var/lib/a".to_owned(), "/opt/b/merged".to_owned()],
        );
        cannot("a table of other trees");
        mount_table(&table, &["/".to_owned()]);
        if root {
            eprintln!("skipped a table that cannot be read: these tests run as root");
        } else {
            std::fs::set_permissions(&table, std::fs::Permissions::from_mode(0o000)).unwrap();
            cannot("a table that cannot be read");
            std::fs::set_permissions(&table, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        // The backslash: from awk where there is no od; from neither.
        m.without_programs(&["od"]);
        assert_eq!(read("no od, awk"), ours, "{shell}");
        mount_table(
            &table,
            &["/".to_owned(), mangled(&bin.join("plugins"), false)],
        );
        assert_eq!(read("no od, awk, a mount"), mounted, "{shell}");
        mount_table(&table, &["/".to_owned()]);
        // Without `od` or `awk`, `copy_unpack.sh` (which stays single-quote-safe
        // and cannot contain literal backslashes) conservatively refuses as
        // `not_ours=bin`, while stdin-delivered `machine.sh` and `activate.sh`
        // escape in pure shell.
        m.without_programs(&["od", "awk"]);
        m.df_lines(
            "/dev/sda1 102400000 40000000 48828125 41% /",
            "/dev/sda1 102400000 40000000 48828125 41% /",
            false,
        );
        let out = m.run_fed(
            COPY_SCRIPT,
            &[
                typed,
                STAND_IN_LINE,
                &entries(&stream),
                table.to_str().unwrap(),
            ],
            &stream,
        );
        assert_eq!(
            out, "copied=0\nnot_ours=bin\n",
            "{shell} no backslash at all"
        );
        assert_eq!(contents(&home), before, "{shell} no backslash at all");
    }
}

/// Where there is no mount table, `df` and `stat` compare the folder
/// with its parent as well as with each folder in it, so a folder that
/// is itself a mount point is not ours; and a whole-tree question
/// (`find -xdev` against `find`) sees a file system with something in
/// it mounted at any depth. An answer `find` cannot give is "cannot
/// tell". Stand-in `df`, `stat` and `find`; the shells in turn.
#[test]
fn without_a_table_the_parent_and_the_whole_tree_are_asked() {
    for shell in shells() {
        let m = Machine::new(shell);
        let no_table = m.path("no-mountinfo");
        let typed = "~/.smithagents";
        let bin = m.daemon_home().join("bin");
        m.place_stand_in(&bin);
        std::fs::create_dir_all(bin.join("plugins").join("x")).unwrap();
        let read = |what: &str| {
            let out = m.run(MACHINE_SCRIPT, &[typed, "", no_table.to_str().unwrap()]);
            let (_, machine) =
                parse_machine(&out).unwrap_or_else(|e| panic!("{shell} {what}: {e:?}: {out}"));
            (machine.bin, machine.bin_refusal(), machine.mounts_known)
        };
        let ours = (Some(BinFolder::Ours), None, true);
        let mounted = (
            Some(BinFolder::NotOurs),
            Some(RemoteError::ForeignBin),
            true,
        );
        let line = |point: &str| format!("/dev/sda1 102400000 40000000 48828125 41% {point}");
        let real = std::fs::canonicalize(&bin).unwrap();
        let at_bin = real.to_str().unwrap();

        m.df_lines(&line("/"), &line("/"), false);
        assert_eq!(read("one df"), ours, "{shell}");
        assert!(
            m.calls("df").contains(&format!("-P {}/..", bin.display())),
            "{shell}: {:?}",
            m.calls("df")
        );
        // bin itself a mount point: its own mount point is not its
        // parent's.
        m.df_lines(&line(at_bin), &line(at_bin), false);
        m.df_parent(&line("/"));
        assert_eq!(read("df, a mount at bin"), mounted, "{shell}");
        // A mount deep in it: the whole tree says so; a find that
        // cannot answer is cannot tell (the home's own df reads).
        m.df_lines(&line("/"), &line("/"), false);
        m.find_says(false);
        assert_eq!(read("a deep mount"), mounted, "{shell}");
        m.find_says(true);
        assert_eq!(read("find fails"), mounted, "{shell}");
        std::fs::remove_file(m.path("bin").join("find")).unwrap();
        // stat: the parent's device too.
        m.without_programs(&["df"]);
        m.stat_says("41", "41", "41");
        assert_eq!(read("one device"), ours, "{shell}");
        m.stat_says("40", "41", "41");
        assert_eq!(read("stat, a mount at bin"), mounted, "{shell}");
    }
}

/// What is removed is asked again just before it is removed: the stop
/// between the activation's test and its removals can take 17 s. Here
/// the daemon's SIGTERM puts a mount table that names a mount in
/// `bin.old` in the place of one that names none (a test mounts
/// nothing). With a `bin.old` there before: it is not removed, the
/// activation answers `not_ours=bin.old`, nothing was moved, and the
/// daemon of `bin` is started again. With none: the `bin` this run moved
/// to `bin.old` is not removed at the end, and the new daemon is in
/// place and started. The shells in turn.
#[test]
fn what_is_removed_is_asked_again_just_before() {
    for shell in shells() {
        let m = Machine::new(shell);
        m.ps_knows_the_daemons();
        let table = m.path("mountinfo");
        let next = m.path("mountinfo.next");
        for (name, old_there) in [("before", true), ("at-the-end", false)] {
            let what = format!("{shell} {name}");
            let typed = format!("~/{name}");
            let home = m.home().join(name);
            let (bin, new, old) = (home.join("bin"), home.join("bin.new"), home.join("bin.old"));
            m.own_stand_in(&home, OnTerm::WritesTheTable);
            m.place_stand_in(&new);
            mark(&new, "new");
            if old_there {
                m.place_stand_in(&old);
                mark(&old, "old");
            }
            let real = std::fs::canonicalize(&home).unwrap();
            mount_table(&table, &["/".to_owned()]);
            mount_table(
                &next,
                &[
                    "/".to_owned(),
                    mangled(&real.join("bin.old").join("plugins"), false),
                ],
            );
            assert!(parse_start(&m.start(&typed, ""), None).is_ok(), "{what}");
            let kept = if old_there {
                contents(&old)
            } else {
                contents(&bin)
            };
            let out = m.run(ACTIVATE_SCRIPT, &[&typed, "", table.to_str().unwrap()]);
            assert_eq!(
                std::fs::read(&table).unwrap(),
                std::fs::read(&next).unwrap(),
                "{what}"
            );
            if old_there {
                assert!(
                    out.starts_with("stopped=1\nmoved=0\nnot_ours=bin.old\nstarted=1\n"),
                    "{what}: {out}"
                );
                assert_eq!(
                    parse_activate(&out, None),
                    Err(left_as_it_is("bin.old")),
                    "{what}"
                );
                assert_eq!(contents(&old), kept, "{what}");
                assert!(marked(&new, "new") && !marked(&bin, "new"), "{what}");
            } else {
                assert!(
                    out.starts_with("stopped=1\nmoved=1\nstarted=1\n"),
                    "{what}: {out}"
                );
                assert_eq!(contents(&old), kept_as(&kept, &bin, &old), "{what}");
                assert!(marked(&bin, "new") && !new.exists(), "{what}");
            }
            m.on_term(OnTerm::Ends);
            assert_eq!(m.run(STOP_SCRIPT, &[&typed]), "stopped=1\n", "{what}");
        }
    }
}

/// `contents` of the folder `from` as they read at `to`: the same
/// files, each path moved from `from` to `to`.
fn kept_as(kept: &[(PathBuf, String)], from: &Path, to: &Path) -> Vec<(PathBuf, String)> {
    kept.iter()
        .map(|(path, what)| {
            let rest = path.strip_prefix(from).unwrap();
            let moved = if rest.as_os_str().is_empty() {
                to.to_path_buf()
            } else {
                to.join(rest)
            };
            (moved, what.clone())
        })
        .collect()
}

/// Every file and folder under `dir`, `dir` itself left out, with its
/// size, mode and modification time, in order.
fn tree(dir: &Path) -> Vec<(PathBuf, u64, u32, std::time::SystemTime)> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    let mut found = Vec::new();
    for path in paths {
        let meta = std::fs::symlink_metadata(&path).unwrap();
        let is_dir = meta.is_dir();
        found.push((
            path.clone(),
            meta.len(),
            meta.mode(),
            meta.modified().unwrap(),
        ));
        if is_dir {
            found.extend(tree(&path));
        }
    }
    found
}

/// The machine check and the tools' check under every `sh` of
/// [`shells()`], each on a thread of its own: a machine with a usable
/// `timeout` (the stand-in), logind and the user's own service manager
/// answering, `df` answering one line, a `/proc` of the fake machine's
/// (the script's own replaced, as in
/// [`a_name_is_read_from_proc_where_there_is_one`]) and the five tools,
/// run by a login shell whose profile puts a folder of its own first in
/// `PATH`. Then each script through every login shell of
/// [`login_shells`], answering the same (with no usable `timeout` or
/// `perl` by then, which costs least). No script changes anything under
/// the remote's `HOME`, and none leaves a process behind.
#[test]
fn the_machine_and_tools_scripts_read_the_same_in_every_shell() {
    std::thread::scope(|threads| {
        for shell in shells() {
            std::thread::Builder::new()
                .name(shell.to_owned())
                .spawn_scoped(threads, move || machine_and_tools(shell))
                .unwrap();
        }
    });
}

fn machine_and_tools(shell: &'static str) {
    let m = Machine::new(shell);
    let (home, bin) = (m.home(), m.path("bin"));
    let profile = format!("/path/to/profile/bin:{}:/usr/bin:/bin", bin.display());
    m.login_shell(&format!(
        "if [ \"$1\" = -lc ]; then shift; PATH={}; export PATH; exec /bin/sh -c \"$@\"; fi\n\
         exec /bin/sh \"$@\"",
        quoted(&profile)
    ));
    m.timeout_stand_in();
    m.busctl_answers(Some(true), Some(true), true);
    m.df_answers("/dev/sda1 102400000 40000000 48828125 41% /");
    m.tools();
    let proc = m.path("proc");
    std::fs::create_dir_all(proc.join("net")).unwrap();
    let entry = |at: &str, state: &str| {
        format!(
            "   0: {at} 00000000:0000 {state} 00000000:00000000 00:00000000 00000000  1000 0 1\n"
        )
    };
    let head =
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid\n";
    // 7443 listens; 7444 is a connection, not a listener; 7445
    // listens on IPv6.
    let tcp = format!(
        "{head}{}{}",
        entry("0100007F:1D13", "0A"),
        entry("0100007F:1D14", "01")
    );
    std::fs::write(proc.join("net").join("tcp"), tcp).unwrap();
    let tcp6 = format!("{head}{}", entry(&format!("{}:1D15", "0".repeat(32)), "0A"));
    std::fs::write(proc.join("net").join("tcp6"), tcp6).unwrap();
    let from = "\"/proc/";
    assert_eq!(
        MACHINE_SCRIPT.as_str().matches(from).count(),
        10,
        "it reads /proc so"
    );
    let script = MACHINE_SCRIPT
        .as_str()
        .replace(from, &format!("\"{}/", proc.display()));

    // Each run changes nothing under the remote's HOME.
    let unchanged = |run: &dyn Fn() -> String| {
        for name in ["timeout", "busctl", "df", "perl"] {
            let _ = std::fs::remove_file(m.path(&format!("{name}.calls")));
        }
        let before = tree(&home);
        let out = run();
        assert_eq!(tree(&home), before, "{shell}: {out}");
        out
    };
    let read = |home: &str, port: &str| {
        let out = unchanged(&|| m.run_text(&script, &[home, port]));
        parse_machine(&out).unwrap_or_else(|e| panic!("{shell}: {e:?}: {out}"))
    };
    let (check, found) = read("~/.smithagents", "7443");
    assert_eq!(
        check.home,
        home.join(".smithagents").to_str().unwrap(),
        "{shell}"
    );
    assert_eq!(check.daemon, DaemonFound::Missing, "{shell}");
    let everything = ParsedMachine {
        login_shell: Some(m.path("login-sh").to_str().unwrap().to_owned()),
        tar: true,
        home_exists: false,
        bin: Some(BinFolder::Absent),
        writable: Some(true),
        free_bytes: Some(50_000_000_000),
        usable_timeout: true,
        ends_processes_at_logout: Some(true),
        lingers: Some(true),
        user_manager: Some(true),
        port_listening: Some(true),
        bin_others: None,
        mounts_known: true,
    };
    assert_eq!(found, everything, "{shell}");
    let asked = |question: &str| format!("-k 1 3 busctl {question}");
    assert_eq!(
        m.calls("timeout"),
        [
            "-k 1 3 true".to_owned(),
            asked(&m.linger_question()),
            asked(KILLS_QUESTION),
            asked(MANAGER_QUESTION),
        ],
        "{shell}"
    );
    // The home is not there: the free space where it would be made,
    // and whether `df` can be read there (this stand-in refuses `-P`,
    // and this machine's `stat` says mounts can be told).
    assert_eq!(
        m.calls("df"),
        [
            format!("-Pk {}", home.display()),
            format!("-P {}", home.display())
        ],
        "{shell}"
    );

    // A connection on the port is not a listener; one on IPv6 is; no
    // port, nothing read.
    assert_eq!(
        read("~/.smithagents", "7444").1.port_listening,
        Some(false),
        "{shell}"
    );
    assert_eq!(
        read("~/.smithagents", "7445").1.port_listening,
        Some(true),
        "{shell}"
    );
    assert_eq!(read("~/.smithagents", "").1.port_listening, None, "{shell}");

    // A file system whose name holds a space shifts the fields: the
    // used figure would stand where the free one is. Only a line whose
    // fifth field is the capacity (it ends in %) is read; else the free
    // space is not known.
    for line in [
        "dev@host:/my share 1000000 900000 100000 90% /mnt",
        "/dev/sda1 102400000 40000000 48828125 41 /",
        "/dev/sda1 102400000 40000000",
        "",
    ] {
        m.df_answers(line);
        assert_eq!(
            read("~/.smithagents", "").1.free_bytes,
            None,
            "{shell} {line:?}"
        );
    }
    m.df_answers("/dev/sda1 102400000 40000000 48828125 41% /");

    // The home there, and a home under a folder no one may write in.
    std::fs::create_dir(home.join(".smithagents")).unwrap();
    let there = read("~/.smithagents", "").1;
    assert_eq!(
        (there.home_exists, there.writable),
        (true, Some(true)),
        "{shell}"
    );
    assert_eq!(
        m.calls("df"),
        [
            format!("-Pk {}/.smithagents", home.display()),
            format!("-P {}/.smithagents", home.display())
        ],
        "{shell}"
    );
    let locked = home.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let blocked = read("~/locked/deeper/sa", "").1;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!blocked.home_exists, "{shell}");
    if blocked.writable == Some(true) {
        eprintln!("skipped a home that cannot be made: this user can write in a 0500 folder");
    } else {
        assert_eq!(blocked.writable, Some(false), "{shell}");
    }
    assert_eq!(
        m.calls("df"),
        [
            format!("-Pk {}", locked.display()),
            format!("-P {}", locked.display())
        ],
        "{shell}"
    );

    // A user who does not linger: the user's own service manager is
    // not asked.
    m.busctl_answers(Some(false), Some(true), true);
    let alone = read("~/.smithagents", "").1;
    assert_eq!(
        (
            alone.lingers,
            alone.ends_processes_at_logout,
            alone.user_manager
        ),
        (Some(false), Some(true), None),
        "{shell}"
    );
    assert_eq!(
        m.calls("busctl"),
        [m.linger_question(), KILLS_QUESTION.to_owned()],
        "{shell}"
    );
    // One that does: its manager not answering is a reading too.
    m.busctl_answers(Some(true), Some(false), false);
    let alone = read("~/.smithagents", "").1;
    assert_eq!(
        (
            alone.lingers,
            alone.ends_processes_at_logout,
            alone.user_manager
        ),
        (Some(true), Some(false), Some(false)),
        "{shell}"
    );

    // The tools, each found on the login shell's PATH and asked through
    // `timeout -k 1 5` under the list it was found in: git under that
    // PATH, the others under the folders the daemon there searches.
    let out = unchanged(&|| m.run_tools(&[]));
    let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{shell}: {e:?}: {out}"));
    let [first, second] = m.fixed_args();
    let searched = format!(
        "{profile}:{}:{first}:{second}:{}",
        home.join(".local/share/mise/shims").display(),
        home.join(".local/bin").display()
    );
    for (tool, (name, line)) in Tool::ALL.into_iter().zip(TOOL_LINES) {
        assert_eq!(tool.command(), name);
        let found = tools
            .get(tool)
            .unwrap_or_else(|| panic!("{shell}: no {name}"));
        assert_eq!(found.path, bin.join(name).to_str().unwrap(), "{shell}");
        assert_eq!(found.version_line.as_deref(), Some(line), "{shell}");
        let path = std::fs::read_to_string(m.path(&format!("{name}.path"))).unwrap();
        let list = if name == "git" { &profile } else { &searched };
        assert_eq!(&path, list, "{shell} {name}");
    }
    let mut bounded = vec![
        "-k 1 3 true".to_owned(),
        format!(
            "-k 1 5 {} -lc echo; printf smithagents_path=; printenv PATH",
            m.path("login-sh").display()
        ),
    ];
    bounded.extend(
        TOOL_LINES.map(|(name, _)| format!("-k 1 5 {} --version", bin.join(name).display())),
    );
    assert_eq!(m.calls("timeout"), bounded, "{shell}");
    assert_eq!(
        unchanged(&|| m.run(OWN_CONNECTION_SCRIPT, &[])),
        "smithagents_alone=1\n",
        "{shell}"
    );

    // Each through every login shell, the same answer. What a login
    // shell could misread is the text, not the branch it takes: here,
    // with no usable timeout or perl, the quickest.
    m.timeout_refuses_k();
    m.perl_refuses();
    let fixed = m.fixed_args();
    let runs: [(Script, &[&str]); 3] = [
        (MACHINE_SCRIPT, &["~/.smithagents", ""]),
        (TOOLS_SCRIPT, &[&fixed[0], &fixed[1]]),
        (OWN_CONNECTION_SCRIPT, &[]),
    ];
    for (script, args) in runs {
        let expected = unchanged(&|| m.run(script, args));
        for login in login_shells() {
            let out = unchanged(&|| m.run_in(&login, script, args));
            assert_eq!(out, expected, "{login:?} with sh as {shell}");
        }
    }
    m.assert_nothing_left(shell);
    assert_eq!(
        pwned_files(m.scratch.path()),
        Vec::<String>::new(),
        "{shell}"
    );
}

/// Every `--version` the tools' check runs is given the settings that
/// keep mise and Codex from writing anything there or asking the
/// network (measured, decision 97), mise's that keep a shim from
/// installing a version it does not have (measured), and `agy` its own
/// as well, and runs in `/`, as the daemon's own version check does
/// (where no project's mise configuration applies): each stand-in
/// records the environment and the folder it was run with. A program
/// found through mise's shims runs mise, so each of them gets mise's.
/// The shells in turn.
#[test]
fn a_version_request_writes_nothing_and_calls_nobody() {
    for shell in shells() {
        let m = Machine::new(shell);
        m.timeout_refuses_k();
        m.perl_refuses();
        m.tools();
        let out = m.run_tools(&[]);
        let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{shell}: {e:?}: {out}"));
        for (tool, (name, line)) in Tool::ALL.into_iter().zip(TOOL_LINES) {
            let what = format!("{shell} {name}");
            let found = tools.get(tool).unwrap_or_else(|| panic!("{what}"));
            assert_eq!(found.version_line.as_deref(), Some(line), "{what}");
            let env = std::fs::read_to_string(m.path(&format!("{name}.env"))).unwrap();
            let given: Vec<&str> = env.lines().collect();
            for setting in [
                "MISE_DISABLE_UPDATE_WARNING=1",
                "MISE_STATE_DIR=/dev/null/mise",
                "CODEX_HOME=/dev/null/codex",
                "MISE_NOT_FOUND_AUTO_INSTALL=false",
            ] {
                assert!(given.contains(&setting), "{what}: {env}");
            }
            let cwd = std::fs::read_to_string(m.path(&format!("{name}.cwd"))).unwrap();
            assert_eq!(cwd, "/\n", "{what}");
            assert_eq!(
                given.contains(&"AGY_CLI_DISABLE_AUTO_UPDATE=true"),
                name == "agy",
                "{what}: {env}"
            );
        }
    }
}

/// A `timeout` or a `perl` the script's `PATH` finds at a relative path
/// is not used: each `--version` runs in `/`, where that path would name
/// another program or none. Either way every tool's line is read, with
/// no bound of its own. The shells in turn.
#[test]
fn a_timeout_or_perl_at_a_relative_path_is_not_used() {
    for shell in shells() {
        let m = Machine::new(shell);
        m.tools();
        m.perl_refuses();
        let rel = m.home().join("rel");
        std::fs::create_dir(&rel).unwrap();
        let path = format!("rel:{}:/usr/bin:/bin", m.path("bin").display());
        for (timeout, perl) in [
            ("[ \"$1\" = -k ] || exit 125\nshift 3\nexec \"$@\"", None),
            (
                "case \"$1\" in -k*) exit 125;; esac\nshift\nexec \"$@\"",
                Some("if [ \"$2\" = \"exit 0\" ]; then exit 0; fi\nshift 3\nexec \"$@\""),
            ),
        ] {
            script(&rel.join("timeout"), timeout);
            if let Some(perl) = perl {
                script(&rel.join("perl"), perl);
            }
            let out = m.run_tools(&[("PATH", path.as_str())]);
            let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{shell}: {e:?}"));
            for (tool, (name, line)) in Tool::ALL.into_iter().zip(TOOL_LINES) {
                let found = tools.get(tool).unwrap_or_else(|| panic!("{shell} {name}"));
                assert_eq!(
                    found.version_line.as_deref(),
                    Some(line),
                    "{shell} {name} perl: {}",
                    perl.is_some()
                );
            }
        }
    }
}

/// Each tool but git is found where the daemon there will find it
/// (`finder_path!`): a stand-in `claude` alone in each of those places
/// in turn is found there, and asked under the list searched, which
/// holds the one shims folder mise's variables choose (`MISE_DATA_DIR`
/// over `XDG_DATA_HOME`, an empty one read as unset). The login shell's
/// `PATH` comes first, and git is found on it alone. That `PATH` here is
/// a folder holding its own `printenv` and nothing else, so no tool is
/// looked for in this machine's system folders. The shells in turn.
#[test]
fn the_tools_are_found_where_the_daemon_there_finds_them() {
    for shell in shells() {
        let m = Machine::new(shell);
        m.timeout_refuses_k();
        m.perl_refuses();
        let home = m.home();
        let login = m.path("login-bin");
        std::fs::create_dir(&login).unwrap();
        std::os::unix::fs::symlink("/usr/bin/printenv", login.join("printenv")).unwrap();
        m.login_shell(&format!(
            "if [ \"$1\" = -lc ]; then shift; PATH={}; export PATH; \
             exec /bin/sh -c \"$@\"; fi\nexec /bin/sh \"$@\"",
            quoted(&login)
        ));
        let [first, second] = m.fixed_args();
        let local = home.join(".local").join("bin");
        let searched = |shims: &Path| {
            format!(
                "{}:{}:{first}:{second}:{}",
                login.display(),
                shims.display(),
                local.display()
            )
        };
        let shims = home.join(".local/share/mise/shims");
        let (data, xdg) = (m.path("mise-data"), m.path("xdg"));
        let (data_dir, xdg_dir) = (data.to_str().unwrap(), xdg.to_str().unwrap());
        let places = [
            (shims.clone(), vec![], shims.clone()),
            (
                data.join("shims"),
                vec![("MISE_DATA_DIR", data_dir), ("XDG_DATA_HOME", xdg_dir)],
                data.join("shims"),
            ),
            (
                xdg.join("mise/shims"),
                vec![("XDG_DATA_HOME", xdg_dir)],
                xdg.join("mise/shims"),
            ),
            (shims.clone(), vec![("MISE_DATA_DIR", "")], shims.clone()),
            (PathBuf::from(&first), vec![], shims.clone()),
            (PathBuf::from(&second), vec![], shims.clone()),
            (local.clone(), vec![], shims.clone()),
        ];
        for (folder, env, chosen) in places {
            let what = format!("{shell} {} {env:?}", folder.display());
            let placed = m.tool_in("claude", &folder);
            let out = m.run_tools(&env);
            let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{what}: {e:?}: {out}"));
            let claude = tools
                .get(Tool::ClaudeCode)
                .unwrap_or_else(|| panic!("{what}: {out}"));
            assert_eq!(claude.path, placed.to_str().unwrap(), "{what}");
            assert_eq!(
                claude.version_line.as_deref(),
                Some("2.1.332 (Claude Code)"),
                "{what}"
            );
            let path = std::fs::read_to_string(m.path("claude.path")).unwrap();
            assert_eq!(path, searched(&chosen), "{what}");
            for tool in [Tool::Git, Tool::Mise, Tool::Agy, Tool::Codex] {
                assert_eq!(tools.get(tool), None, "{what} {tool:?}");
            }
            std::fs::remove_file(&placed).unwrap();
        }

        // One on the login shell's PATH and one in the shims: the
        // login shell's.
        let ahead = m.tool_in("claude", &login);
        let behind = m.tool_in("claude", &shims);
        let tools = parse_tools(&m.run_tools(&[])).unwrap();
        let claude = tools.get(Tool::ClaudeCode).unwrap();
        assert_eq!(claude.path, ahead.to_str().unwrap(), "{shell}");
        for placed in [ahead, behind] {
            std::fs::remove_file(placed).unwrap();
        }
        // A git in the shims folder only: not found.
        m.tool_in("git", &shims);
        let tools = parse_tools(&m.run_tools(&[])).unwrap();
        assert_eq!(tools.get(Tool::Git), None, "{shell}");
    }
}

/// The check takes the first program the daemon's finder would take,
/// not merely the first `command -v` finds: a program its group or
/// others can write is passed over for a later one; so is a folder
/// anyone can write, and a program another user owns (a stand-in `ls`
/// says so: a test cannot make another user's file). A folder its group
/// can write is used when the user owns it, and a link is followed to
/// the program it names, which is found at the link's own path. git is
/// looked up on the login shell's `PATH` as it was: one there its group
/// can write is found. The shells in turn.
#[test]
fn the_check_takes_what_the_daemons_finder_trusts() {
    for shell in shells() {
        let m = Machine::new(shell);
        m.timeout_refuses_k();
        m.perl_refuses();
        let me = std::fs::metadata(m.scratch.path()).unwrap().uid();
        assert_ne!(me, 4242, "the stand-in owner must be another user");
        let home = m.home();
        let login = m.path("login-bin");
        std::fs::create_dir(&login).unwrap();
        std::os::unix::fs::symlink("/usr/bin/printenv", login.join("printenv")).unwrap();
        m.login_shell(&format!(
            "if [ \"$1\" = -lc ]; then shift; PATH={}; export PATH; \
             exec /bin/sh -c \"$@\"; fi\nexec /bin/sh \"$@\"",
            quoted(&login)
        ));
        let [first, second] = m.fixed_args().map(PathBuf::from);
        let shims = home.join(".local/share/mise/shims");
        let local = home.join(".local").join("bin");
        std::fs::create_dir_all(&shims).unwrap();
        let found = |tool: Tool, what: &str| {
            let out = m.run_tools(&[]);
            let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{shell} {what}: {e:?}"));
            tools
                .get(tool)
                .map(|found| PathBuf::from(&found.path))
                .unwrap_or_else(|| panic!("{shell} {what}: {out}"))
        };
        let mode = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };

        // A program its group, or others, can write: the next one.
        let later = m.tool_in("claude", &first);
        let refused = shims.join("claude");
        script(&refused, "exit 9");
        for writable in [0o775, 0o757] {
            mode(&refused, writable);
            assert_eq!(
                found(Tool::ClaudeCode, "a writable program"),
                later,
                "{shell} {writable:o}"
            );
        }
        std::fs::remove_file(&refused).unwrap();
        std::fs::remove_file(&later).unwrap();

        // A folder its group or others can write: passed over.
        let in_shims = m.tool_in("claude", &shims);
        let later = m.tool_in("claude", &second);
        for writable in [0o777, 0o775] {
            mode(&shims, writable);
            assert_eq!(
                found(Tool::ClaudeCode, "a writable folder"),
                later,
                "{shell} {writable:o}"
            );
        }
        mode(&shims, 0o755);
        std::fs::remove_file(&later).unwrap();

        // A program another user owns: passed over.
        let later = m.tool_in("claude", &local);
        m.stand_in_program(
            "ls",
            &format!(
                "if [ $# = 2 ] && [ \"$1\" = -lndL ] && [ \"$2\" = {} ]; then \
                 echo \"-rwxr-xr-x  1 4242  20  120 Nov 30 12:00 $2\"; exit 0; fi\n\
                 exec /bin/ls \"$@\"",
                quoted(&in_shims)
            ),
        );
        assert_eq!(found(Tool::ClaudeCode, "another user's"), later, "{shell}");
        std::fs::remove_file(m.path("bin").join("ls")).unwrap();
        for placed in [&later, &in_shims] {
            std::fs::remove_file(placed).unwrap();
        }

        // A link, as a shim is: followed to the program, found as itself.
        let link = shims.join("claude");
        std::os::unix::fs::symlink(m.path("stand-in").join("tool"), &link).unwrap();
        assert_eq!(found(Tool::ClaudeCode, "a link"), link, "{shell}");
        std::fs::remove_file(&link).unwrap();

        // git: the login shell's PATH, as it was.
        let git = login.join("git");
        std::fs::copy(m.path("stand-in").join("tool"), &git).unwrap();
        mode(&git, 0o775);
        assert_eq!(found(Tool::Git, "git"), git, "{shell}");
    }
}

/// Behavioral equivalence between `tools_bootstrap.sh` (`TOOLS_SCRIPT`) and
/// `smithagents_plugin_host::CommandFinder`.
#[test]
fn the_tools_places_are_the_finders_in_its_order() {
    use smithagents_plugin_host::CommandFinder;

    // `CommandFinder::default()` includes all FINDER_FIXED_DIRS.
    let default_finder = CommandFinder::default();
    let default_dirs: Vec<PathBuf> = default_finder.dirs().to_vec();
    for fixed in FINDER_FIXED_DIRS {
        let fixed_path = PathBuf::from(fixed);
        assert!(
            default_dirs.contains(&fixed_path),
            "CommandFinder::default().dirs() missing {fixed}: {default_dirs:?}"
        );
    }
    let commands_src = include_str!("../../plugin-host/src/commands.rs");
    for needle in [
        "fn trusted_ancestors(",
        "std::fs::symlink_metadata",
        "fn dir_mode_ok(",
    ] {
        assert!(
            commands_src.contains(needle),
            "commands.rs missing {needle}"
        );
    }

    for shell in shells() {
        let m = Machine::new(shell);
        m.timeout_refuses_k();
        m.perl_refuses();
        let home = m.home();
        let path_dir = m.path("login-path-dir");
        let mise_custom = m.path("mise-custom");
        let xdg_custom = m.path("xdg-custom");
        std::fs::create_dir_all(path_dir.clone()).unwrap();
        std::fs::create_dir_all(mise_custom.join("shims")).unwrap();
        std::fs::create_dir_all(xdg_custom.join("mise").join("shims")).unwrap();
        std::fs::create_dir_all(home.join(".local/share/mise/shims")).unwrap();
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();

        let fixed = m.fixed_args().map(PathBuf::from);
        m.login_shell(&format!(
            "if [ \"$1\" = -lc ]; then shift; PATH={}:/usr/bin:/bin; export PATH; \
             exec /bin/sh -c \"$@\"; fi\nexec /bin/sh \"$@\"",
            quoted(&path_dir)
        ));

        // Populate `claude` in `~/.local/bin` and `codex` in custom `MISE_DATA_DIR/shims`,
        // `mise` in fixed[0], `agy` in login PATH, and verify `TOOLS_SCRIPT` finds the exact
        // same binaries as `CommandFinder::new(dirs)`.
        let claude_local = m.tool_in("claude", &home.join(".local/bin"));
        let codex_mise = m.tool_in("codex", &mise_custom.join("shims"));
        let mise_fixed = m.tool_in("mise", &fixed[0]);
        let agy_path = m.tool_in("agy", &path_dir);

        let finder = CommandFinder::new(vec![
            path_dir.clone(),
            mise_custom.join("shims"),
            fixed[0].clone(),
            fixed[1].clone(),
            home.join(".local/bin"),
        ]);
        let out = m.run_tools(&[
            ("MISE_DATA_DIR", mise_custom.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg_custom.to_str().unwrap()),
        ]);
        let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{shell}: {e:?}: {out}"));

        for (tool, cmd) in [
            (Tool::Mise, "mise"),
            (Tool::ClaudeCode, "claude"),
            (Tool::Agy, "agy"),
            (Tool::Codex, "codex"),
        ] {
            let expected = finder
                .find(cmd)
                .unwrap_or_else(|| panic!("{shell}: finder missing {cmd}"));
            let got = tools
                .get(tool)
                .unwrap_or_else(|| panic!("{shell}: tools missing {cmd}: {out}"));
            assert_eq!(PathBuf::from(&got.path), expected, "{shell} {cmd}");
        }
        assert_eq!(
            PathBuf::from(&tools.get(Tool::ClaudeCode).unwrap().path),
            claude_local
        );
        assert_eq!(
            PathBuf::from(&tools.get(Tool::Codex).unwrap().path),
            codex_mise
        );
        assert_eq!(
            PathBuf::from(&tools.get(Tool::Mise).unwrap().path),
            mise_fixed
        );
        assert_eq!(PathBuf::from(&tools.get(Tool::Agy).unwrap().path), agy_path);
    }
}

#[test]
fn empty_home_refuses_tilde_expansion_in_every_script() {
    for shell in shells() {
        let m = Machine::new(shell);
        let run_empty_home = |script: Script, args: &[&str]| -> String {
            let nonce = new_nonce();
            let mut words = vec![ShellWord::new(&nonce).unwrap()];
            words.extend(args.iter().map(|a| ShellWord::new(a).unwrap()));
            let mut cmd = m.login(&["/bin/sh"], &stdin_command(&words));
            cmd.env("HOME", "");
            let raw = m.output_of_piped(&["/bin/sh"], cmd, script.as_str().as_bytes());
            unwrap_framed(&raw, &nonce)
        };
        for (script, args) in [
            (CHECK_SCRIPT, &["~/.smithagents"][..]),
            (MACHINE_SCRIPT, &["~/.smithagents", "", "/dev/null"][..]),
            (START_SCRIPT, &["~/.smithagents", ""][..]),
            (ACTIVATE_SCRIPT, &["~/.smithagents", "", "/dev/null"][..]),
            (STOP_SCRIPT, &["~/.smithagents"][..]),
            (LOG_SCRIPT, &["~/.smithagents"][..]),
        ] {
            let out = run_empty_home(script, args);
            assert!(
                out.contains("HOME is not set"),
                "{shell} expected HOME error, got: {out}"
            );
        }
        // COPY_SCRIPT via sh -c
        let nonce = new_nonce();
        let words = [
            ShellWord::new(&nonce).unwrap(),
            ShellWord::new("~/.smithagents").unwrap(),
            ShellWord::new(STAND_IN_LINE).unwrap(),
            ShellWord::new("1").unwrap(),
            ShellWord::new("/dev/null").unwrap(),
        ];
        let mut cmd = m.login(&["/bin/sh"], &copy_command(&words));
        cmd.env("HOME", "");
        let raw = m.output_of(&["/bin/sh"], cmd);
        let out = unwrap_framed(&raw, &nonce);
        assert!(
            out.contains("copied=0") && out.contains("HOME is not set"),
            "{shell}: {out}"
        );
    }
}

#[test]
fn sentinel_framing_discards_motd_and_spoofed_headers() {
    let nonce = new_nonce();
    let other_nonce = new_nonce();
    let raw = format!(
        "Welcome to remote host!\n\
         smithagents_check=1\n\
         os=Spoofed\n\
         BEGIN {other_nonce}\n\
         error=spoofed frame\n\
         END {other_nonce}\n\
         BEGIN {nonce}\n\
         smithagents_check=1\n\
         os=Linux\n\
         arch=x86_64\n\
         user_home=/home/test\n\
         home=/home/test/.smithagents\n\
         daemon=\n\
         running=0\n\
         END {nonce}\n\
         trailing logout line\n"
    );
    let lines = extract_framed(&raw, &nonce).expect("valid frame");
    let body = format!("{}\n", lines.join("\n"));
    let parsed = parse_check(&body).expect("check parses");
    assert_eq!(parsed.os, "linux");
    assert_eq!(parsed.arch, "x86_64");

    let truncated = format!("BEGIN {nonce}\nsmithagents_check=1\n");
    assert!(extract_framed(&truncated, &nonce).is_err());
}

#[test]
fn login_path_handles_csh_and_tcsh_when_installed() {
    for shell_bin in ["/bin/csh", "/bin/tcsh"] {
        if !Path::new(shell_bin).exists() {
            continue;
        }
        let m = Machine::new("/bin/sh");
        let home = m.home();
        m.tool_in("claude", &home.join(".local/bin"));
        // Run TOOLS_SCRIPT with SHELL=/bin/csh (or /bin/tcsh) and verify it does
        // not hang or error even if csh prints startup lines.
        let out = m.run_tools(&[("SHELL", shell_bin)]);
        let tools = parse_tools(&out).unwrap_or_else(|e| panic!("{shell_bin}: {e:?}: {out}"));
        assert!(tools.get(Tool::ClaudeCode).is_some(), "{shell_bin}: {out}");
    }
}

/// Without a usable `timeout` (none on the machine, or one that refuses
/// `-k`), neither logind nor the user's own service manager is asked
/// anything: lingering and the two other readings are empty. The shells
/// run side by side, each on one machine, the two in turn.
#[test]
fn without_a_usable_timeout_logind_is_not_asked() {
    let own_timeout = system_timeout();
    if let Some(own) = own_timeout {
        eprintln!("skipped \"no timeout\": this machine has {own} on the fake machine's PATH");
    }
    type Setup = fn(&Machine);
    let machines: [(&str, Setup); 2] = [
        ("no timeout", Machine::no_timeout),
        ("a timeout that refuses -k", Machine::timeout_refuses_k),
    ];
    std::thread::scope(|threads| {
        for shell in shells() {
            threads.spawn(move || {
                let m = Machine::new(shell);
                m.busctl_answers(Some(true), Some(true), true);
                for (name, setup) in machines {
                    if name == "no timeout" && own_timeout.is_some() {
                        continue;
                    }
                    m.timeout_stand_in();
                    setup(&m);
                    let _ = std::fs::remove_file(m.path("busctl.calls"));
                    let out = m.run(MACHINE_SCRIPT, &["~/.smithagents", ""]);
                    let what = format!("{shell} {name}");
                    for line in ["timeout=0", "linger=", "logout_kill=", "user_manager="] {
                        assert!(out.lines().any(|l| l == line), "{what}: {out}");
                    }
                    let (_, found) = parse_machine(&out).unwrap();
                    assert!(!found.usable_timeout, "{what}");
                    let readings = (
                        found.lingers,
                        found.ends_processes_at_logout,
                        found.user_manager,
                    );
                    assert_eq!(readings, (None, None, None), "{what}");
                    assert_eq!(m.calls("busctl"), Vec::<String>::new(), "{what}");
                }
            });
        }
    });
}

/// The bound of a tool's `--version` (5 s), and a margin for a busy
/// machine. The margin proves the hung tool was cut: the hung `agy`
/// ([`Machine::agy_hangs_in_a_child`]) ends by itself after 30 s, so the
/// bound plus the margin (25 s) stays under that, and the margin is still
/// wide enough for a loaded machine.
const BOUND: std::time::Duration = std::time::Duration::from_secs(5);
const MARGIN: std::time::Duration = std::time::Duration::from_secs(20);

/// `<bin>/<name>` of the fake machine.
fn bin_path(m: &Machine, name: &str) -> String {
    m.path("bin").join(name).display().to_string()
}

/// The tools' check on `m` ([`Machine::timed_tools`]), taking at
/// least `least` and less than `least` plus [`MARGIN`]: every tool
/// found, each but `agy` with its line, `agy` (which hung) with none.
fn bounded_tools(m: &Machine, what: &str, least: std::time::Duration) {
    let (out, took) = m.timed_tools();
    assert!(took >= least && took < least + MARGIN, "{what}: {took:?}");
    let tools = parse_tools(&out).unwrap();
    for (tool, (name, line)) in Tool::ALL.into_iter().zip(TOOL_LINES) {
        let found = tools
            .get(tool)
            .unwrap_or_else(|| panic!("{what}: no {name}"));
        let expected = (name != "agy").then_some(line);
        assert_eq!(found.version_line.as_deref(), expected, "{what}");
    }
    assert!(m.path("hung.pid").exists(), "{what}");
}

/// Each tool's `--version` is asked through the machine's usable
/// `timeout -k 1 5`; else through a usable `perl`'s watch of 5 s; else
/// with no bound of its own. The `agy` here hangs as real tools do: a
/// wrapper that runs its program as a child, which holds the output
/// open for as long as it lives. Its line is read for no longer than
/// its bound, whatever still holds its output: the script stops at its
/// own status line. A bound that ends the whole process group (as
/// coreutils' `timeout` and the `perl` watch do) leaves nothing
/// running; one that ends one process (busybox's `timeout`) leaves the
/// child, which the test then ends itself; with no bound, a tool that
/// returned at once and left a child holding its output is read at
/// once, the child left. Every other tool's line is read each time.
/// `agy` gets `AGY_CLI_DISABLE_AUTO_UPDATE=true` through each (its
/// stand-ins end at once without it). Each shell and each bound runs on
/// a thread of its own: the bounds are mostly waiting.
#[test]
fn each_version_is_bounded_by_timeout_else_perl_else_the_call() {
    /// Through a timeout that ends the tool's whole group: a line
    /// printed before the bound ended it is no version.
    fn through_a_timeout_that_ends_its_group(shell: &'static str) {
        let m = Machine::new(shell);
        m.timeout_group_stand_in();
        m.tools();
        m.agy_hangs_in_a_child("1.0", false);
        let what = format!("{shell} through a timeout that ends its group");
        bounded_tools(&m, &what, BOUND);
        let agy = format!("-k 1 5 {} --version", bin_path(&m, "agy"));
        assert!(m.calls("timeout").contains(&agy), "{what}");
        m.assert_nothing_left(&what);
    }

    /// Through a timeout that ends one process: the child is left, and
    /// the call goes on all the same.
    fn through_a_timeout_that_ends_one_process(shell: &'static str) {
        let m = Machine::new(shell);
        m.timeout_stand_in();
        m.tools();
        m.agy_hangs_in_a_child("", false);
        let what = format!("{shell} through a timeout that ends one process");
        bounded_tools(&m, &what, BOUND);
        let child = std::fs::read_to_string(m.path("hung.child")).unwrap();
        m.assert_left(&[child], &what);
        m.end_the_child();
        m.assert_nothing_left(&what);
    }

    /// Through perl's watch, where timeout does not take -k; then, on
    /// the same machine (one new program for macOS to look at, not a
    /// machine's), with neither: a tool that returned at once and left
    /// a child holding its output is read at once.
    fn through_perl_then_unbounded(shell: &'static str) {
        let m = Machine::new(shell);
        m.timeout_refuses_k();
        m.perl_stand_in();
        m.tools();
        m.agy_hangs_in_a_child("", false);
        let what = format!("{shell} through perl");
        bounded_tools(&m, &what, BOUND);
        let mut watched = vec![
            "-e exit 0".to_owned(),
            format!(
                "-e {} 5 {} -lc echo; printf smithagents_path=; printenv PATH",
                PERL_WATCH,
                m.path("login-sh").display()
            ),
        ];
        watched.extend(
            TOOL_LINES
                .map(|(name, _)| format!("-e {} 5 {} --version", PERL_WATCH, bin_path(&m, name))),
        );
        assert_eq!(m.calls("perl"), watched, "{what}");
        assert_eq!(m.calls("timeout"), ["-k 1 3 true"], "{what}");
        m.assert_nothing_left(&what);

        m.perl_refuses();
        m.tools();
        m.agy_leaves_a_child();
        for name in ["timeout", "perl"] {
            std::fs::remove_file(m.path(&format!("{name}.calls"))).unwrap();
        }
        let what = format!("{shell} unbounded");
        let (out, took) = m.timed_tools();
        let tools = parse_tools(&out).unwrap();
        assert!(took < BOUND, "{what}: {took:?}");
        for (tool, (_, line)) in Tool::ALL.into_iter().zip(TOOL_LINES) {
            let found = tools.get(tool).unwrap();
            assert_eq!(found.version_line.as_deref(), Some(line), "{what}");
        }
        assert_eq!(m.calls("timeout"), ["-k 1 3 true"], "{what}");
        assert_eq!(m.calls("perl"), ["-e exit 0"], "{what}");
        let child = std::fs::read_to_string(m.path("hung.child")).unwrap();
        m.assert_left(&[child], &what);
        m.end_the_child();
        m.assert_nothing_left(&what);
    }

    type Check = fn(&'static str);
    let checks: [Check; 3] = [
        through_a_timeout_that_ends_its_group,
        through_a_timeout_that_ends_one_process,
        through_perl_then_unbounded,
    ];
    std::thread::scope(|threads| {
        for shell in shells() {
            for check in checks {
                threads.spawn(move || check(shell));
            }
        }
    });
}

/// The `perl` watch run by this machine's own `/usr/bin/perl` (the
/// fake machine then has no stand-in `perl`, and a `timeout` that
/// refuses `-k`), under every shell: a stand-in in `sh` cannot prove
/// that a process group is ended. The `agy` that hangs in a child is
/// ended with its child at 5 s; under `/bin/sh`, one that ignores
/// SIGTERM (its child too) is ended by the SIGKILL 1 s later. Nothing
/// is left: neither the tool, its child nor the watch.
#[test]
fn the_perl_watch_ends_a_real_tools_whole_group() {
    let perl = Path::new("/usr/bin/perl");
    if !perl.exists() {
        eprintln!("skipped: this machine has no /usr/bin/perl");
        return;
    }
    /// Nothing the run started is still there: `hung.pid`, `hung.child`,
    /// and no process (the watch) that names the machine's `agy`, a
    /// little after the run (the watch looks every 0.1 s).
    fn none_left(m: &Machine, what: &str) {
        let agy = bin_path(m, "agy");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let ps = Command::new("/bin/ps")
                .args(["-Ao", "pid=,command="])
                .output()
                .unwrap();
            let ps = String::from_utf8_lossy(&ps.stdout).into_owned();
            let named: Vec<&str> = ps.lines().filter(|l| l.contains(&agy)).collect();
            if named.is_empty() && m.left_running().is_empty() {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what}: {named:?} {:?}",
                m.left_running()
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    std::thread::scope(|threads| {
        for shell in shells() {
            threads.spawn(move || {
                let m = Machine::new(shell);
                m.timeout_refuses_k();
                m.tools();
                m.agy_hangs_in_a_child("1.0", false);
                let what = format!("{shell} through the real perl");
                bounded_tools(&m, &what, BOUND);
                none_left(&m, &what);
                assert_eq!(m.calls("timeout"), ["-k 1 3 true"], "{what}");
                if shell == "/bin/sh" {
                    m.agy_hangs_in_a_child("", true);
                    let what = format!("{shell} through the real perl, SIGTERM ignored");
                    bounded_tools(&m, &what, BOUND + std::time::Duration::from_secs(1));
                    none_left(&m, &what);
                }
            });
        }
    });
}
