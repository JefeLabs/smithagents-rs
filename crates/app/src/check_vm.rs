//! What "Check the machine" says, as lines a person reads.
//!
//! [`check_sections`] turns what the check read on another machine (a
//! [`MachineCheck`], or the failure) into sections of lines, each marked
//! [`Severity::Fine`], [`Severity::Warning`] or [`Severity::Blocker`]. The
//! sentences are the plan's table; a sentence the app already has for an
//! error is called from where it lives ([`remote_failure_text`],
//! [`machine_kind_text`], [`size_text`]), never copied.
//!
//! A Blocker is a line whose error is one that stops an install
//! ([`install_stops`] for [`InstallKind::Install`]), SSH's own failure, or a
//! daemon running beside a program file that is missing or cannot be used.
//! The same line is a Warning where no copy is needed (this app's daemon,
//! or a newer one, is there): nothing is copied, so what only a copy needs
//! stops nothing.
//!
//! Pure: no window, no thread and no reading of a clock (the running text
//! takes both instants), of the environment or of a file but the folder of
//! this computer's bundles (`BundleRoots::find`), which one pass reads twice:
//! once in the library's own question ([`install_stops`]), and once more for
//! the line of the machine's kind ("This app has a daemon for it.").
//! [`check_warnings`] makes the whole pass again. So a screen computes the
//! sections once, when the check ends, and never as it draws. Nothing here
//! logs: a line can hold the runtime's name, its destination, its folder as
//! typed, a tool's version line and ssh's last line, which the app's log
//! never holds.
//!
//! What the other machine said reaches a line only as the client cleaned and
//! bounded it, where it reads it: the login shell, a tool's version line and
//! the names of the entries of `bin` in `parse_machine` and `parse_tools`
//! (`text::line`), `os` and `arch` in [`machine_kind_text`], ssh's last line
//! in `ssh.rs`'s `clean`. That last line is cleaned once more here
//! ([`cleaned`]) before it is quoted, so that a line holds no hidden
//! character and no line break whatever built the error.

use std::time::{Duration, Instant};

use smithagents_client::remote::{
    install_stops, version_order, BundleRoots, DaemonFound, InstallKind, Machine, MachineCheck,
    RemoteError, Tool, VersionOrder,
};
use smithagents_core::daemon::DaemonVersion;
use smithagents_core::text;

use crate::workspace_vm::{machine_kind_text, remote_failure_text, size_text};
use crate::workspaces::{DataPathChoice, RuntimeId, SshRuntime, WorkspaceId};

/// What is checked: the New form's values (`name` the runtime's shown name:
/// the runtime name typed, else the destination), or a listed runtime on
/// another machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckTarget {
    New {
        name: String,
        runtime: SshRuntime,
    },
    Listed {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
}

/// How a line weighs: a Blocker stops an install, a Warning does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Fine,
    Warning,
    Blocker,
}

/// A line a person reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckLineVm {
    pub severity: Severity,
    pub text: String,
}

/// A titled run of lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSectionVm {
    pub title: &'static str,
    pub lines: Vec<CheckLineVm>,
}

/// While it runs: whether SSH got through, and since when (GPUI's clock);
/// then its sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckState {
    Running { connected: bool, since: Instant },
    Done(Vec<CheckSectionVm>),
}

pub const CHECK_LABEL: &str = "Check the machine";
pub const CHECK_AGAIN_LABEL: &str = "Check again";
pub const SSH_STEP: &str = "Connect over SSH";
pub const SSH_SECTION: &str = "SSH";
pub const MACHINE_SECTION: &str = "The machine";
pub const TOOLS_SECTION: &str = "Tools";
pub const SMITHAGENTS_SECTION: &str = "SmithAgents there";
pub const ONE_OPERATION_TEXT: &str = "Wait for the steps under way to end.";
/// What a sentence that says "with Edit…" gains when the runtime is the one
/// the shell shows (S28): how the runtime the app is connected to is
/// reached does not change.
pub const EDIT_ON_OPEN_TEXT: &str = " To change its SSH fields, show another runtime of this \
     Workspace first, or open another Workspace.";
/// What an older daemon's line ends with (D3's second table).
pub const UPGRADE_HINT: &str = " Upgrade… on this runtime's row replaces it, after asking.";

/// Free space from which the line is Fine: 1 GB.
const FREE_ENOUGH: u64 = 1_000_000_000;
/// The most characters of ssh's last line, as the client keeps them.
const LAST_LINE_CHARS: usize = 256;

/// What the check says, `name` the runtime's shown name, `ssh` its values as
/// typed, `open` whether it is the runtime the shell shows (S28: a "with
/// Edit…" sentence gains [`EDIT_ON_OPEN_TEXT`]).
///
/// A failure of the check is one section, "SSH": its sentence, and that
/// nothing else could be checked.
pub fn check_sections(
    name: &str,
    ssh: &SshRuntime,
    open: bool,
    result: &Result<MachineCheck, RemoteError>,
    bundles: &BundleRoots,
    expected: &DaemonVersion,
) -> Vec<CheckSectionVm> {
    match result {
        Ok(check) => sections_of(name, ssh, open, check, bundles, expected),
        Err(error) => {
            let after = match error {
                RemoteError::SshMissing
                | RemoteError::SshFailed { .. }
                | RemoteError::SshTimedOut => {
                    "Nothing else could be checked until SSH gets through."
                }
                _ => "Nothing else could be checked.",
            };
            let said = remote_failure_text(name, ssh.destination.as_str(), &cleaned(error));
            vec![CheckSectionVm {
                title: SSH_SECTION,
                lines: vec![
                    line(Severity::Blocker, said),
                    line(Severity::Fine, after.to_owned()),
                ],
            }]
        }
    }
}

/// What a check that ended without an answer says (its work stopped before
/// it could tell, or the runner went first), `name` the runtime's shown
/// name: one section, [`CHECK_LABEL`], of one Warning line.
pub fn no_answer_sections(name: &str) -> Vec<CheckSectionVm> {
    vec![CheckSectionVm {
        title: CHECK_LABEL,
        lines: vec![line(
            Severity::Warning,
            format!("The check of {name} ended without an answer. Nothing was changed there."),
        )],
    }]
}

/// The Warning lines' texts, which the steps show.
pub fn check_warnings(
    name: &str,
    ssh: &SshRuntime,
    open: bool,
    check: &MachineCheck,
    bundles: &BundleRoots,
    expected: &DaemonVersion,
) -> Vec<String> {
    sections_of(name, ssh, open, check, bundles, expected)
        .into_iter()
        .flat_map(|section| section.lines)
        .filter(|line| line.severity == Severity::Warning)
        .map(|line| line.text)
        .collect()
}

/// "Check the machine"'s done text: [`machine_kind_text`], then
/// ` · <tool> <version>` for each tool found with a version, in
/// [`Tool::ALL`]'s order.
pub fn machine_text(check: &MachineCheck) -> String {
    let mut text = machine_kind_text(&check.check.os, &check.check.arch);
    if let Ok(tools) = &check.tools {
        for tool in Tool::ALL {
            if let Some(version) = tools.get(tool).and_then(|found| found.version()) {
                text.push_str(&format!(" · {} {version}", tool.shown()));
            }
        }
    }
    text
}

/// The running line: [`SSH_STEP`] or [`CHECK_LABEL`], then ` · ` and the
/// time passed (0 s when `now` is before `since`).
pub fn check_running_text(connected: bool, since: Instant, now: Instant) -> String {
    let label = if connected { CHECK_LABEL } else { SSH_STEP };
    format!(
        "{label} · {}",
        elapsed_text(now.saturating_duration_since(since))
    )
}

/// "Check the machine: build box".
pub fn check_title(name: &str) -> String {
    format!("{CHECK_LABEL}: {name}")
}

/// "Check the machine of build box".
pub fn check_button_label(name: &str) -> String {
    format!("{CHECK_LABEL} of {name}")
}

/// "Check the machine of build box again".
pub fn check_again_label(name: &str) -> String {
    format!("{CHECK_LABEL} of {name} again")
}

/// "Fine: …", "Warning: …" or "Blocker: …": a line's accessible name, so a
/// state is never told by colour alone.
pub fn line_label(line: &CheckLineVm) -> String {
    let state = match line.severity {
        Severity::Fine => "Fine",
        Severity::Warning => "Warning",
        Severity::Blocker => "Blocker",
    };
    format!("{state}: {}", line.text)
}

/// "12 s" under a minute, "1 min 5 s" from it (whole seconds, rounded down).
pub fn elapsed_text(passed: Duration) -> String {
    let seconds = passed.as_secs();
    match seconds {
        0..=59 => format!("{seconds} s"),
        _ => format!("{} min {} s", seconds / 60, seconds % 60),
    }
}

/// The line for a connection of its own that failed. One that signed in and
/// did not answer as expected ([`RemoteError::BadAnswer`]) says so; any other
/// did not sign in: ssh's last line, or "no answer in time" where there is
/// none (a timeout, or a failure that printed nothing).
pub fn own_connection_text(destination: &str, error: &RemoteError) -> String {
    if let RemoteError::BadAnswer(_) = error {
        return format!(
            "A connection of its own to {destination}, as the SSH port-forward makes, signed in \
             but did not answer as expected. Check that \"ssh -o ControlMaster=no -o \
             ControlPath=none {destination} true\" works in a terminal without printing or \
             asking anything."
        );
    }
    let why = match cleaned(error) {
        RemoteError::SshFailed { last_line } if !last_line.is_empty() => last_line,
        _ => "no answer in time".to_owned(),
    };
    // A last line usually ends its own sentence.
    let stop = if why.ends_with('.') { "" } else { "." };
    format!(
        "A connection of its own to {destination}, as the SSH port-forward makes, did not sign \
         in: {why}{stop} Check that \"ssh -o ControlMaster=no -o ControlPath=none {destination} \
         true\" works in a terminal without asking anything."
    )
}

/// git is not there: agents can work only in plain folders.
pub fn git_missing_text(name: &str) -> String {
    format!(
        "git is not installed on {name}, so agents there can work only in plain folders until it \
         is installed."
    )
}

/// None of the three agent programs is there.
pub fn no_agent_program_text(name: &str) -> String {
    format!(
        "No agent program is installed on {name}, so agents cannot run there yet. Install Claude \
         Code, agy or Codex on that machine, and sign in there. SmithAgents never signs in for \
         you."
    )
}

/// What is missing of the agent programs, and what agents there can use
/// meanwhile; None when none is missing, or all three are (that is
/// [`no_agent_program_text`]'s).
pub fn missing_programs_text(name: &str, missing: &[Tool]) -> Option<String> {
    let (gone, there): (Vec<Tool>, Vec<Tool>) = Tool::AGENT_PROGRAMS
        .into_iter()
        .partition(|tool| missing.contains(tool));
    if gone.is_empty() || there.is_empty() {
        return None;
    }
    let shown = |tools: &[Tool], joiner: &str| {
        tools
            .iter()
            .map(|tool| tool.shown())
            .collect::<Vec<_>>()
            .join(joiner)
    };
    Some(format!(
        "Not found on {name}: {}. Agents there can use {} only until they are installed.",
        shown(&gone, ", "),
        shown(&there, " and ")
    ))
}

fn line(severity: Severity, text: String) -> CheckLineVm {
    CheckLineVm { severity, text }
}

/// `error` with ssh's last line, and the copy's, read once more as one line
/// of at most 256 characters (`text::line`): each hidden character and
/// line break is white space, and each run of white space one space, so
/// what a line or a step's row quotes of it holds neither, whatever built
/// the error. Every other variant is as it is.
pub(crate) fn cleaned(error: &RemoteError) -> RemoteError {
    match error {
        RemoteError::SshFailed { last_line } => RemoteError::SshFailed {
            last_line: text::line(last_line, LAST_LINE_CHARS),
        },
        RemoteError::ForwardFailed { last_line } => RemoteError::ForwardFailed {
            last_line: text::line(last_line, LAST_LINE_CHARS),
        },
        RemoteError::CopyFailed { last_line } => RemoteError::CopyFailed {
            last_line: text::line(last_line, LAST_LINE_CHARS),
        },
        other => other.clone(),
    }
}

/// What one check's lines are made from.
struct Lines<'a> {
    name: &'a str,
    ssh: &'a SshRuntime,
    open: bool,
    check: &'a MachineCheck,
    /// What stops an install on this machine: a line whose error is one of
    /// these is a Blocker.
    stops: Vec<RemoteError>,
}

impl Lines<'_> {
    /// `error`'s sentence, the app's.
    fn said(&self, error: &RemoteError) -> String {
        remote_failure_text(self.name, self.ssh.destination.as_str(), &cleaned(error))
    }

    /// Blocker where `error` stops an install, else Warning.
    fn weight(&self, error: &RemoteError) -> Severity {
        if self.stops.contains(error) {
            Severity::Blocker
        } else {
            Severity::Warning
        }
    }

    /// The line of `error`, weighed so, with the clause about Edit… when it
    /// is wanted and the runtime is the open Workspace's.
    fn stop_line(&self, error: &RemoteError, edit: bool) -> CheckLineVm {
        let mut text = self.said(error);
        if edit && self.open {
            text.push_str(EDIT_ON_OPEN_TEXT);
        }
        line(self.weight(error), text)
    }
}

fn sections_of(
    name: &str,
    ssh: &SshRuntime,
    open: bool,
    check: &MachineCheck,
    bundles: &BundleRoots,
    expected: &DaemonVersion,
) -> Vec<CheckSectionVm> {
    let lines = Lines {
        name,
        ssh,
        open,
        check,
        stops: install_stops(check, InstallKind::Install, bundles, expected),
    };
    vec![
        CheckSectionVm {
            title: SSH_SECTION,
            lines: ssh_lines(&lines),
        },
        CheckSectionVm {
            title: MACHINE_SECTION,
            lines: machine_lines(&lines, bundles),
        },
        CheckSectionVm {
            title: TOOLS_SECTION,
            lines: tools_lines(&lines),
        },
        CheckSectionVm {
            title: SMITHAGENTS_SECTION,
            lines: smithagents_lines(&lines, expected),
        },
    ]
}

fn ssh_lines(c: &Lines) -> Vec<CheckLineVm> {
    let destination = c.ssh.destination.as_str();
    let mut lines = vec![line(
        Severity::Fine,
        format!(
            "{destination} answers over SSH: its host key is known on this computer, and your \
             key is accepted without a prompt."
        ),
    )];
    lines.push(match &c.check.own_connection {
        Ok(()) => line(
            Severity::Fine,
            "A connection of its own, as the SSH port-forward makes, signs in without a prompt \
             too."
                .to_owned(),
        ),
        Err(error) => {
            // Without HTTPS the port-forward is the only way in.
            let severity = match c.ssh.data_path {
                DataPathChoice::PortForward => Severity::Blocker,
                DataPathChoice::Auto => Severity::Warning,
            };
            line(severity, own_connection_text(destination, error))
        }
    });
    lines
}

fn machine_lines(c: &Lines, bundles: &BundleRoots) -> Vec<CheckLineVm> {
    let check = &c.check.check;
    let machine = &c.check.machine;
    let home = c.ssh.home.as_str();
    let mut lines = Vec::new();

    // The kind, and whether this app has a daemon for it. Where no copy is
    // needed, a kind without one stops nothing and is only named.
    let kind = machine_kind_text(&check.os, &check.arch);
    let no_bundle = c.stops.iter().find(|e| {
        matches!(
            e,
            RemoteError::NoBundle { .. } | RemoteError::BadBundle { .. }
        )
    });
    lines.push(match no_bundle {
        Some(error) => line(Severity::Blocker, c.said(error)),
        None if bundles.find(&check.os, &check.arch).is_ok() => line(
            Severity::Fine,
            format!("{kind}. This app has a daemon for it."),
        ),
        None => line(Severity::Fine, format!("{kind}.")),
    });

    lines.push(line(
        Severity::Fine,
        match &machine.login_shell {
            Some(shell) => format!("A POSIX sh runs there; your login shell is {shell}."),
            None => "A POSIX sh runs there.".to_owned(),
        },
    ));

    match machine.writable {
        Some(false) => lines.push(c.stop_line(&RemoteError::NotWritable, true)),
        Some(true) if machine.home_exists => {
            lines.push(line(Severity::Fine, format!("{home} can be written.")));
        }
        Some(true) => lines.push(line(
            Severity::Fine,
            format!("{home} does not exist yet, and can be made."),
        )),
        None => lines.push(line(
            Severity::Warning,
            format!("Whether {home} can be written could not be checked."),
        )),
    }

    // What `bin` is. Where nothing could tell what is mounted, the machine
    // reads `bin` as not ours only because of that: that is said instead,
    // since "choose another folder" would be the wrong advice twice.
    if !machine.mounts_known {
        lines.push(c.stop_line(&RemoteError::CannotTellMounts, true));
    } else if let Some(refusal) = machine.bin_refusal() {
        let edit = matches!(refusal, RemoteError::ForeignBin);
        lines.push(c.stop_line(&refusal, edit));
    }

    if let Some(free) = machine.free_bytes {
        let no_room = c
            .stops
            .iter()
            .find(|e| matches!(e, RemoteError::NoRoom { .. }));
        lines.push(match no_room {
            Some(error) => line(Severity::Blocker, c.said(error)),
            None if free >= FREE_ENOUGH => {
                line(Severity::Fine, format!("{} free there.", size_text(free)))
            }
            None => line(
                Severity::Warning,
                format!(
                    "Only {} free there; agents' worktrees need room.",
                    size_text(free)
                ),
            ),
        });
    }

    lines.push(if machine.tar {
        line(Severity::Fine, "tar is there.".to_owned())
    } else {
        c.stop_line(&RemoteError::NoTar, false)
    });

    lines.extend(logout_line(machine, &check.os));
    lines
}

/// What the machine does with a user's processes at logout, as far as it was
/// read: nothing is said of what was not.
fn logout_line(machine: &Machine, os: &str) -> Option<CheckLineVm> {
    const LEAVES_OUT: &str = "SmithAgents does not read whether that setting leaves your user out.";
    match machine.ends_processes_at_logout {
        Some(false) => Some(line(
            Severity::Fine,
            "This machine is not set to end users' processes at logout: the daemon started \
             inside the SSH session keeps running after that session ends, unless that machine \
             names your user in a list of users to end (\"KillOnlyUsers\"), which SmithAgents \
             does not read."
                .to_owned(),
        )),
        Some(true) => match (machine.lingers, machine.user_manager) {
            (Some(true), Some(true)) => Some(line(
                Severity::Fine,
                format!(
                    "This machine is set to end users' processes at logout. Lingering is on, so \
                     SmithAgents starts the daemon outside the SSH session where \"systemd-run \
                     --user\" works there, and it keeps running after the session ends. \
                     {LEAVES_OUT}"
                ),
            )),
            (Some(true), Some(false)) => Some(line(
                Severity::Warning,
                format!(
                    "This machine is set to end users' processes at logout, and your user's \
                     service manager does not answer over SSH there, so the daemon is started \
                     inside the SSH session and may stop when that session closes. The next \
                     connect starts it again. {LEAVES_OUT}"
                ),
            )),
            // Lingering, and whether the manager answers was not read. The
            // machine's script never answers so: where it read the setting
            // and the user lingers, it always reads whether the manager
            // answers. Only a check built by hand comes here, and no
            // sentence of the table would be true of it.
            (Some(true), None) => None,
            (Some(false) | None, _) => Some(line(
                Severity::Warning,
                format!(
                    "This machine is set to end users' processes at logout, so the daemon may \
                     stop when the SSH session that started it closes; the next connect starts \
                     it again. To keep it running, run \"loginctl enable-linger\" there once, as \
                     that user: on most machines it needs no administrator; where it is \
                     refused, an administrator has to run it. From the next start, SmithAgents \
                     then starts the daemon outside the SSH session where \"systemd-run --user\" \
                     works there. SmithAgents never runs it and never changes that setting \
                     itself. {LEAVES_OUT}"
                ),
            )),
        },
        None if os == "linux" && !machine.usable_timeout => Some(line(
            Severity::Fine,
            "Whether this machine ends a user's processes at logout was not checked: it has no \
             \"timeout\" that takes \"-k\". Without one, SmithAgents starts the daemon inside \
             the SSH session, so where the machine ends a user's processes at logout, the \
             daemon stops when that session closes."
                .to_owned(),
        )),
        None => None,
    }
}

fn tools_lines(c: &Lines) -> Vec<CheckLineVm> {
    let tools = match &c.check.tools {
        Ok(tools) => tools,
        Err(error) => {
            return vec![line(
                Severity::Warning,
                format!("The tools there could not be checked: {}", c.said(error)),
            )]
        }
    };
    let mut lines = Vec::new();
    let mut missing = Vec::new();
    for tool in Tool::ALL {
        let agent = Tool::AGENT_PROGRAMS.contains(&tool);
        let shown = tool.shown();
        match tools.get(tool) {
            Some(found) => lines.push(match found.version() {
                Some(version) if agent => line(
                    Severity::Fine,
                    format!("{shown} {version} · sign-in not checked"),
                ),
                Some(version) => line(Severity::Fine, format!("{shown} {version}")),
                None => line(
                    Severity::Warning,
                    format!(
                        "{shown} is there, but did not say its version.{}",
                        if agent { " It is used anyway." } else { "" }
                    ),
                ),
            }),
            None if tool == Tool::Git => {
                lines.push(line(Severity::Warning, git_missing_text(c.name)));
            }
            None if agent => missing.push(tool),
            None => lines.push(line(Severity::Fine, format!("{shown}: not found."))),
        }
    }
    if missing.len() == Tool::AGENT_PROGRAMS.len() {
        lines.push(line(Severity::Warning, no_agent_program_text(c.name)));
    } else if let Some(text) = missing_programs_text(c.name, &missing) {
        lines.push(line(Severity::Fine, text));
    }
    lines
}

fn smithagents_lines(c: &Lines, expected: &DaemonVersion) -> Vec<CheckLineVm> {
    let report = &c.check.check;
    let running = report.running.as_ref();
    let mut lines = Vec::new();
    match &report.daemon {
        // A daemon runs beside a program file that is not there or cannot
        // be used: an install stops no daemon, so it stops here.
        DaemonFound::Missing | DaemonFound::Unusable if running.is_some() => lines.push(line(
            Severity::Blocker,
            c.said(&RemoteError::RunsWithoutProgram),
        )),
        DaemonFound::Missing => lines.push(line(
            Severity::Fine,
            format!(
                "No SmithAgents daemon in {} yet; an install puts one there.",
                c.ssh.home.as_str()
            ),
        )),
        DaemonFound::Unusable => lines.push(line(
            Severity::Warning,
            format!(
                "{} Reinstall daemon… replaces it, after asking.",
                c.said(&RemoteError::Unusable)
            ),
        )),
        DaemonFound::Found(version) => lines.push(match version_order(version, expected) {
            VersionOrder::Same => line(
                Severity::Fine,
                format!(
                    "This app's daemon ({}, protocol {}) is installed there{}.",
                    version.version,
                    version.protocol,
                    if running.is_some() {
                        ", and running"
                    } else {
                        ""
                    }
                ),
            ),
            VersionOrder::Older => {
                let older = RemoteError::Older {
                    running: version.clone(),
                    needed: expected.clone(),
                };
                line(
                    c.weight(&older),
                    format!("{} An install stops here;{UPGRADE_HINT}", c.said(&older)),
                )
            }
            VersionOrder::Newer => {
                let newer = RemoteError::Newer {
                    running: version.clone(),
                    needed: expected.clone(),
                };
                line(c.weight(&newer), c.said(&newer))
            }
        }),
    }
    // The daemon's HTTPS port, where there is one.
    if c.ssh.data_path == DataPathChoice::Auto {
        let port = c.ssh.https_port;
        match c.check.machine.port_listening {
            Some(false) => lines.push(line(Severity::Fine, format!("Port {port} is free there."))),
            Some(true) => {
                let its_own = running
                    .and_then(|info| info.tls.as_ref())
                    .map(|tls| tls.port)
                    == Some(port);
                lines.push(if its_own {
                    line(
                        Severity::Fine,
                        format!("Port {port} is this runtime's daemon's."),
                    )
                } else {
                    let mut text = c.said(&RemoteError::PortInUse { port });
                    if c.open {
                        text.push_str(EDIT_ON_OPEN_TEXT);
                    }
                    line(Severity::Warning, text)
                });
            }
            None => {}
        }
    }
    lines
}
