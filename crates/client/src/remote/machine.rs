//! What "Check the machine" found there ([`MachineCheck`]): what
//! [`super::MACHINE_SCRIPT`] and [`super::TOOLS_SCRIPT`] print, read.
//!
//! What the other machine prints is its own text, never trusted: a login
//! script prints what it likes, and a login shell's name, a tool's path or
//! what a tool says for `--version` can hold anything. Each is kept as one
//! line, its hidden characters gone and its length bounded (`text::line`),
//! and nothing of it is logged here. A tool's path is never shown either,
//! so the `Debug` of a [`ToolFound`] leaves it out. Numbers are digits
//! alone, else not known. An error says what was wrong, never what was
//! answered.

use std::fmt;

use smithagents_core::text;

use super::check::{parse_check, CheckReport};
use super::error::RemoteError;

/// The line the machine check prints before its own keys, after the
/// check's.
const MACHINE_MARKER: &str = "smithagents_machine=1";
/// The line the tools' check prints before its keys.
const TOOLS_MARKER: &str = "smithagents_tools=1";
/// The line the check of a connection of its own prints.
const OWN_CONNECTION_LINE: &str = "smithagents_alone=1";
/// The most characters kept of the login shell's name.
const SHELL_CHARS: usize = 200;
/// The most characters kept of a tool's path.
const PATH_CHARS: usize = 1024;
/// The most characters kept of a tool's version line.
const VERSION_CHARS: usize = 200;
/// The most characters kept of the name of an entry of `bin` that is not
/// SmithAgents' own.
const BIN_OTHER_CHARS: usize = 64;
/// The most names of entries of `bin` that are not SmithAgents' own kept.
const BIN_OTHERS_KEPT: usize = 5;

/// What "Check the machine" found. Nothing in it is a secret but
/// `check.running`'s lockfile, whose Debug hides the token and the
/// fingerprint. Its `Debug` carries no tool's path ([`ToolFound`]), but it
/// does carry that machine's own words as they came: the check's `home`
/// and `user_home` (folders there), its `os` and `arch`, the names of
/// entries of `bin` ([`BinOthers`]), and an error's line: it is for a
/// test's failure, never for a log.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineCheck {
    /// The link's check, as Remote::check answers it: the machine, the daemon there, the one
    /// running.
    pub check: CheckReport,
    pub machine: Machine,
    /// The tools' call; its failure leaves the rest.
    pub tools: Result<Tools, RemoteError>,
    /// A command on a connection of its own (ControlMaster=no, ControlPath=none), as the
    /// port-forward signs in.
    pub own_connection: Result<(), RemoteError>,
}

/// What the machine itself has, as [`super::MACHINE_SCRIPT`] read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// $SHELL there (text::line, 200); None when empty.
    pub login_shell: Option<String>,
    pub tar: bool,
    /// The daemon home exists there.
    pub home_exists: bool,
    /// What `bin` in the daemon home is there (`bin=`); None where it was not read (an answer
    /// without the line, or with another word). Only [`BinFolder::NotOurs`] stops a copy.
    pub bin: Option<BinFolder>,
    /// `test -w` of the home, or of the nearest folder above it that exists; None: none was
    /// found.
    pub writable: Option<bool>,
    /// Free bytes where the home is or would be (df -Pk); None when not read.
    pub free_bytes: Option<u64>,
    /// The machine has a usable `timeout` (Task 4's test). Without one, logind and the user
    /// manager are not asked (the three readings below are None), and the start launches the
    /// daemon inside the session.
    pub usable_timeout: bool,
    /// logind's KillUserProcesses (b true / b false); None where it cannot be read or is not
    /// asked. logind's KillExcludeUsers (root by default) and KillOnlyUsers also decide, and are
    /// not read, so this reading errs towards "ends them".
    pub ends_processes_at_logout: Option<bool>,
    /// This user's Linger (`lingers!`); None where it cannot be read or is not asked.
    pub lingers: Option<bool>,
    /// The user's own service manager answers (busctl --user, the systemd Manager's Version);
    /// asked only when the user lingers (and logind answered both of its questions), else None.
    pub user_manager: Option<bool>,
    /// Something listens on the daemon's HTTPS port (/proc/net/tcp and tcp6, state 0A); None
    /// where it cannot be read, or the runtime has no HTTPS.
    pub port_listening: Option<bool>,
    /// What `bin` holds that is not SmithAgents' own, read when `bin` is a real folder there
    /// that is not a link, can be listed and is not SmithAgents' own (`BinFolder::NotOurs`);
    /// None otherwise, or when the answer had no such lines.
    pub bin_others: Option<BinOthers>,
    /// Whether what is mounted in the daemon's folder there can be told at all (`mounts=`): by
    /// its mount table, else `df`, else `stat`. False only for `mounts=unknown`: a copy would
    /// then be refused, so the run stops before it (`RemoteError::CannotTellMounts`). An answer
    /// without the line (an older script's) reads as true.
    pub mounts_known: bool,
}

impl Machine {
    /// What a `bin` that is not SmithAgents' own stops a copy with: `StrayInBin` when it holds the
    /// daemon's program (decision 95: the owner removes the others there), else `ForeignBin`;
    /// None for any other `bin`.
    pub fn bin_refusal(&self) -> Option<RemoteError> {
        if self.bin != Some(BinFolder::NotOurs) {
            return None;
        }
        Some(match &self.bin_others {
            Some(others) if others.has_daemon => RemoteError::StrayInBin {
                names: others.names.clone(),
                count: others.count,
            },
            _ => RemoteError::ForeignBin,
        })
    }
}

/// The entries of a `bin` there that are not SmithAgents' own (`bin_daemon=`, `bin_others=` and
/// `bin_other=`). Its `Debug` carries the other machine's names: it is for a test's failure,
/// never for a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinOthers {
    /// `bin/smithagentsd` is a plain file there, not a link.
    pub has_daemon: bool,
    /// Up to five entries that are not SmithAgents' own, in the order the shell listed them,
    /// each `text::line(name, 64)`, those with nothing left dropped: the other machine's words,
    /// shown in a sentence only and never logged.
    pub names: Vec<String>,
    /// How many such entries there are in all (digits alone; else the names' count), never
    /// fewer than the names.
    pub count: u64,
}

/// What `bin` in the daemon home is, as [`super::MACHINE_SCRIPT`] read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinFolder {
    /// Nothing is there (`bin=none`).
    Absent,
    /// A folder that is SmithAgents' own (`bin=ours`): a real folder, not a link, that could be
    /// listed and is empty or holds, hidden entries included, nothing but the daemon's program as
    /// a plain file that is not a link and the plugins' folder as a folder that is not a link,
    /// with nothing mounted at it or anywhere below it, as the first of these that can tell says:
    /// the mount table there, else `df -P` of it and of each folder in it (the file system and
    /// the mount point), else `stat`'s device numbers. The kind counts, not only the name: a
    /// folder or a link named as the program, a file or a link named as the plugins' folder, is
    /// not. An install may replace it.
    Ours,
    /// Anything else (`bin=other`): a folder that holds other files (the `bin` of `~/.local` or
    /// `/usr/local`), a hidden one included, or an entry of another kind than its name says, a
    /// folder with something mounted at it or below it (another file system, or a folder of the
    /// same one bound there), or one where nothing can tell, a folder that cannot be listed or
    /// whose `ls -A` lists another number of entries than the shell saw, a link, a file. No copy
    /// or activation touches it: an upgrade would remove what is mounted there with `bin.old`.
    /// A mount, and a listing that does not agree, name nothing (`ForeignBin`, whose sentence
    /// says to choose another folder: removing a mount point's contents is the harm this
    /// prevents).
    NotOurs,
}

/// A program the tools' check looks for there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Git,
    Mise,
    ClaudeCode,
    Agy,
    Codex,
}

impl Tool {
    /// Every tool, in the order the check asks for them and a line names
    /// them.
    pub const ALL: [Tool; 5] = [
        Tool::Git,
        Tool::Mise,
        Tool::ClaudeCode,
        Tool::Agy,
        Tool::Codex,
    ];
    /// The agent programs: Claude Code, agy and Codex.
    pub const AGENT_PROGRAMS: [Tool; 3] = [Tool::ClaudeCode, Tool::Agy, Tool::Codex];

    /// The command's name, as the check looks it up: "git", "mise",
    /// "claude", "agy", "codex".
    pub fn command(self) -> &'static str {
        match self {
            Tool::Git => "git",
            Tool::Mise => "mise",
            Tool::ClaudeCode => "claude",
            Tool::Agy => "agy",
            Tool::Codex => "codex",
        }
    }

    /// Its name as shown: "git", "mise", "Claude Code", "agy", "Codex".
    pub fn shown(self) -> &'static str {
        match self {
            Tool::Git => "git",
            Tool::Mise => "mise",
            Tool::ClaudeCode => "Claude Code",
            Tool::Agy => "agy",
            Tool::Codex => "Codex",
        }
    }
}

/// A tool found there. Its `Debug` leaves out `path` (as `SshOutput`'s leaves out stdout), so
/// anything that prints a MachineCheck's Debug carries no tool's path; it does carry the check's
/// folders (see [`MachineCheck`]).
#[derive(Clone, PartialEq, Eq)]
pub struct ToolFound {
    /// Where command -v found it under the login shell's PATH (text::line, 1024): never shown or
    /// logged here.
    pub path: String,
    /// The first line its --version printed (text::line, 200), when that bounded call exited 0
    /// (decision 13: 5 s by `timeout -k 1 5`, else the `perl` watch of its process group, else
    /// the call's own limit); None: nothing, a failure, or one ended by its limit.
    pub version_line: Option<String>,
}

impl ToolFound {
    /// The first word of the line that starts with a digit and holds a ".", without a trailing
    /// ")" or ","; else the whole line: "2.1.332 (Claude Code)" is "2.1.332", "git version 2.43.0"
    /// "2.43.0", "codex-cli 0.151.0" "0.151.0".
    pub fn version(&self) -> Option<&str> {
        let line = self.version_line.as_deref()?;
        let word = line
            .split_whitespace()
            .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'));
        Some(word.map_or(line, |word| word.trim_end_matches([')', ','])))
    }
}

impl fmt::Debug for ToolFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolFound")
            .field("version_line", &self.version_line)
            .finish_non_exhaustive()
    }
}

/// The tools found there, one of each [`Tool`] at most.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    git: Option<ToolFound>,
    mise: Option<ToolFound>,
    claude_code: Option<ToolFound>,
    agy: Option<ToolFound>,
    codex: Option<ToolFound>,
}

impl Tools {
    pub fn get(&self, tool: Tool) -> Option<&ToolFound> {
        match tool {
            Tool::Git => self.git.as_ref(),
            Tool::Mise => self.mise.as_ref(),
            Tool::ClaudeCode => self.claude_code.as_ref(),
            Tool::Agy => self.agy.as_ref(),
            Tool::Codex => self.codex.as_ref(),
        }
    }

    /// These tools, with `tool` found as `found`.
    pub fn with(mut self, tool: Tool, found: ToolFound) -> Tools {
        let slot = match tool {
            Tool::Git => &mut self.git,
            Tool::Mise => &mut self.mise,
            Tool::ClaudeCode => &mut self.claude_code,
            Tool::Agy => &mut self.agy,
            Tool::Codex => &mut self.codex,
        };
        *slot = Some(found);
        self
    }
}

/// What [`super::MACHINE_SCRIPT`] printed: the check, as [`parse_check`]
/// reads it (NoCheck, BadAnswer), and the machine's own lines, those after
/// the last `smithagents_machine=1`: a line the check printed before them
/// (a lockfile of more than one line, say) cannot stand in for one of
/// them, and the script prints each of its own values on one line. Without
/// that marker, BadAnswer. A key given twice keeps its first value, but
/// `bin_other`, each value of which is a name; unknown keys are ignored.
///
/// `tar`, `home_exists` and `timeout` must be `1` or `0`, else BadAnswer;
/// each reading is `1`, `0`, or not known (empty, missing or anything
/// else); `bin` is `none`, `ours` or `other`, else not known; `free_kb` is
/// digits alone, else not known; `login_shell` is `text::line`'d to 200
/// characters, None when nothing is left of it. With `bin=other` only,
/// `bin_daemon`, `bin_others` and the `bin_other` lines are read
/// ([`BinOthers`]). `mounts=unknown` alone makes `mounts_known` false: any
/// other value, or no such line (an older script's), reads as known.
#[derive(serde::Deserialize)]
struct ToolEntryJson {
    name: String,
    path: String,
    #[serde(default)]
    version_line: Option<String>,
}

#[derive(serde::Deserialize)]
struct ToolsResponseJson {
    tools: Vec<ToolEntryJson>,
}

/// Extract sentinel-framed output of `machine.sh` and parse it.
pub fn parse_machine_framed(
    stdout: &str,
    nonce: &str,
) -> Result<(CheckReport, Machine), RemoteError> {
    let framed = super::scripts::extract_framed(stdout, nonce)
        .map_err(|_| RemoteError::NoCheck)?
        .join("\n");
    parse_machine(&framed)
}

pub fn parse_machine(stdout: &str) -> Result<(CheckReport, Machine), RemoteError> {
    let check = parse_check(stdout)?;
    let keys = Keys::after(stdout, MACHINE_MARKER).ok_or_else(|| {
        RemoteError::BadAnswer(format!("the machine check printed no {MACHINE_MARKER}"))
    })?;
    let bin = match keys.get("bin") {
        Some("none") => Some(BinFolder::Absent),
        Some("ours") => Some(BinFolder::Ours),
        Some("other") => Some(BinFolder::NotOurs),
        _ => None,
    };
    let machine = Machine {
        login_shell: keys
            .get("login_shell")
            .map(|shell| text::line(shell, SHELL_CHARS))
            .filter(|shell| !shell.is_empty()),
        tar: keys.flag("tar")?,
        home_exists: keys.flag("home_exists")?,
        bin,
        writable: keys.reading("writable"),
        free_bytes: keys
            .get("free_kb")
            .filter(|kb| !kb.is_empty() && kb.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|kb| kb.parse::<u64>().ok())
            .and_then(|kb| kb.checked_mul(1024)),
        usable_timeout: keys.flag("timeout")?,
        ends_processes_at_logout: keys.reading("logout_kill"),
        lingers: keys.reading("linger"),
        user_manager: keys.reading("user_manager"),
        port_listening: keys.reading("port_listening"),
        bin_others: match bin {
            Some(BinFolder::NotOurs) => bin_others(&keys),
            _ => None,
        },
        mounts_known: keys.get("mounts") != Some("unknown"),
    };
    Ok((check, machine))
}

/// What a `bin` that is not SmithAgents' own holds that is not, from the
/// machine check's `bin_daemon=`, `bin_others=` and every `bin_other=` line:
/// None without a `bin_daemon` that is `1` or `0`. The first five names
/// with something left once `text::line`'d to 64 characters are kept; the
/// count is `bin_others` when it is digits alone, else the names', and
/// never fewer than the names.
fn bin_others(keys: &Keys) -> Option<BinOthers> {
    let has_daemon = keys.reading("bin_daemon")?;
    let names: Vec<String> = keys
        .all("bin_other")
        .map(|name| text::line(name, BIN_OTHER_CHARS))
        .filter(|name| !name.is_empty())
        .take(BIN_OTHERS_KEPT)
        .collect();
    let kept = names.len() as u64;
    let count = keys
        .get("bin_others")
        .filter(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|count| count.parse::<u64>().ok())
        .unwrap_or(kept)
        .max(kept);
    Some(BinOthers {
        has_daemon,
        names,
        count,
    })
}

/// Extract sentinel-framed output of `tools_bootstrap.sh` / `smithagentsd tools` and parse it.
pub fn parse_tools_framed(stdout: &str, nonce: &str) -> Result<Tools, RemoteError> {
    let framed = super::scripts::extract_framed(stdout, nonce)
        .map_err(|e| RemoteError::BadAnswer(e.to_owned()))?
        .join("\n");
    parse_tools(&framed)
}

/// What [`super::TOOLS_SCRIPT`] printed: either JSON from `smithagentsd tools`
/// or the legacy `key=value` lines after the last `smithagents_tools=1`.
pub fn parse_tools(stdout: &str) -> Result<Tools, RemoteError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        let resp: ToolsResponseJson = serde_json::from_str(trimmed).map_err(|_| {
            RemoteError::BadAnswer("the tools' check printed invalid JSON".to_owned())
        })?;
        let mut tools = Tools::default();
        for tool in Tool::ALL {
            let cmd = tool.command();
            let entry = resp.tools.iter().find(|e| e.name == cmd).ok_or_else(|| {
                RemoteError::BadAnswer(format!("the tools' check printed no {cmd}"))
            })?;
            let path = text::line(&entry.path, PATH_CHARS);
            if path.is_empty() {
                continue;
            }
            let version_line = entry
                .version_line
                .as_deref()
                .map(|line| text::line(line, VERSION_CHARS))
                .filter(|line| !line.is_empty());
            tools = tools.with(tool, ToolFound { path, version_line });
        }
        return Ok(tools);
    }
    let keys = Keys::after(stdout, TOOLS_MARKER).ok_or_else(|| {
        RemoteError::BadAnswer(format!("the tools' check printed no {TOOLS_MARKER}"))
    })?;
    let mut tools = Tools::default();
    for tool in Tool::ALL {
        let name = tool.command();
        let path = keys
            .get(name)
            .ok_or_else(|| RemoteError::BadAnswer(format!("the tools' check printed no {name}")))?;
        let path = text::line(path, PATH_CHARS);
        if path.is_empty() {
            continue;
        }
        let version_line = keys
            .get(&format!("{name}_version"))
            .map(|line| text::line(line, VERSION_CHARS))
            .filter(|line| !line.is_empty());
        tools = tools.with(tool, ToolFound { path, version_line });
    }
    Ok(tools)
}

/// Extract sentinel-framed output of `own_connection.sh` and verify it.
pub fn parse_own_connection_framed(stdout: &str, nonce: &str) -> Result<(), RemoteError> {
    let framed = super::scripts::extract_framed(stdout, nonce)
        .map_err(|e| RemoteError::BadAnswer(e.to_owned()))?
        .join("\n");
    parse_own_connection(&framed)
}

/// What [`super::OWN_CONNECTION_SCRIPT`] printed: Ok when its line came
/// back, after any login script's noise; else BadAnswer.
pub fn parse_own_connection(stdout: &str) -> Result<(), RemoteError> {
    if stdout.lines().any(|line| line == OWN_CONNECTION_LINE) {
        Ok(())
    } else {
        Err(RemoteError::BadAnswer(format!(
            "the connection of its own printed no {OWN_CONNECTION_LINE}"
        )))
    }
}

/// The `key=value` lines of an answer after its marker, in order.
struct Keys<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Keys<'a> {
    /// The lines after the last line that is `marker`; None without one.
    fn after(stdout: &'a str, marker: &str) -> Option<Self> {
        let lines: Vec<&str> = stdout.lines().collect();
        let at = lines.iter().rposition(|line| *line == marker)?;
        Some(Self(
            lines[at + 1..]
                .iter()
                .filter_map(|line| line.split_once('='))
                .collect(),
        ))
    }

    /// The first value of `key`.
    fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .find_map(|(k, value)| (*k == key).then_some(*value))
    }

    /// Every value of `key`, in order.
    fn all<'k>(&'k self, key: &'k str) -> impl Iterator<Item = &'a str> + 'k {
        self.0
            .iter()
            .filter_map(move |(k, value)| (*k == key).then_some(*value))
    }

    /// `1` or `0`; anything else, or none, is BadAnswer.
    fn flag(&self, key: &str) -> Result<bool, RemoteError> {
        match self.get(key) {
            Some("1") => Ok(true),
            Some("0") => Ok(false),
            Some(_) => Err(RemoteError::BadAnswer(format!(
                "the machine check's {key} is neither 0 nor 1"
            ))),
            None => Err(RemoteError::BadAnswer(format!(
                "the machine check printed no {key}"
            ))),
        }
    }

    /// `1` or `0`; anything else, or none, is not known.
    fn reading(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::DaemonFound;

    /// A machine check's answer as the script prints it: a login script's
    /// noise, the link's check, the machine's marker, then `lines`.
    fn machine_answer(lines: &[&str]) -> String {
        let mut out = "Welcome to the box\nsmithagents_check=1\nos=Linux\narch=x86_64\n\
                       user_home=/path/to/home\nhome=/path/to/home/.smithagents\ndaemon=\n\
                       running=0\nsmithagents_machine=1\n"
            .to_owned();
        for line in lines {
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// The lines of a machine with everything, each replaced by the one
    /// given for its key.
    fn machine_lines<'a>(changes: &[&'a str]) -> Vec<&'a str> {
        let mut lines = vec![
            "login_shell=/bin/zsh",
            "tar=0",
            "home_exists=0",
            "bin=none",
            "writable=1",
            "free_kb=48828125",
            "timeout=1",
            "linger=",
            "logout_kill=1",
            "user_manager=0",
            "port_listening=",
        ];
        for change in changes {
            let key = change.split_once('=').map_or(*change, |(key, _)| key);
            lines.retain(|line| !line.starts_with(&format!("{key}=")));
            lines.push(change);
        }
        lines
    }

    /// A tools' check's answer: noise, the marker, then a `<name>=` and a
    /// `<name>_version=` line for each tool, from `found`, else empty.
    fn tools_answer(found: &[(&str, &str, &str)]) -> String {
        let mut out = "Welcome to the box\nsmithagents_tools=1\n".to_owned();
        for tool in Tool::ALL {
            let name = tool.command();
            let (path, line) = found
                .iter()
                .find(|(n, _, _)| *n == name)
                .map_or(("", ""), |(_, path, line)| (*path, *line));
            out.push_str(&format!("{name}={path}\n{name}_version={line}\n"));
        }
        out
    }

    #[test]
    fn the_machine_says_what_it_has() {
        let (check, machine) = parse_machine(&machine_answer(&machine_lines(&[]))).unwrap();
        assert_eq!(
            (check.os.as_str(), check.arch.as_str()),
            ("linux", "x86_64")
        );
        assert_eq!(check.daemon, DaemonFound::Missing);
        assert_eq!(
            machine,
            Machine {
                login_shell: Some("/bin/zsh".into()),
                tar: false,
                home_exists: false,
                bin: Some(BinFolder::Absent),
                writable: Some(true),
                free_bytes: Some(50_000_000_000),
                usable_timeout: true,
                ends_processes_at_logout: Some(true),
                lingers: None,
                user_manager: Some(false),
                port_listening: None,
                bin_others: None,
                mounts_known: true,
            }
        );
        let machine = |changes: &[&str]| {
            parse_machine(&machine_answer(&machine_lines(changes)))
                .unwrap()
                .1
        };
        let all = machine(&[
            "tar=1",
            "home_exists=1",
            "bin=other",
            "writable=0",
            "free_kb=0",
            "timeout=0",
            "linger=1",
            "logout_kill=0",
            "user_manager=1",
            "port_listening=1",
            "login_shell=",
        ]);
        assert_eq!(
            all,
            Machine {
                login_shell: None,
                tar: true,
                home_exists: true,
                bin: Some(BinFolder::NotOurs),
                writable: Some(false),
                free_bytes: Some(0),
                usable_timeout: false,
                ends_processes_at_logout: Some(false),
                lingers: Some(true),
                user_manager: Some(true),
                port_listening: Some(true),
                bin_others: None,
                mounts_known: true,
            }
        );
        // A number is digits alone, and one too large to be bytes is none.
        for free in [
            "free_kb=12x",
            "free_kb=",
            "free_kb= 12",
            "free_kb=-1",
            "free_kb=1e9",
        ] {
            assert_eq!(machine(&[free]).free_bytes, None, "{free}");
        }
        let too_large = format!("free_kb={}", u64::MAX / 1024 + 1);
        assert_eq!(machine(&[&too_large]).free_bytes, None);
        assert_eq!(machine(&["bin=ours"]).bin, Some(BinFolder::Ours));
        // What `bin` is, in any other word or not said, is not known.
        for bin in ["bin=", "bin=Ours", "bin=ours ", "bin=1"] {
            assert_eq!(machine(&[bin]).bin, None, "{bin}");
        }
        let mut without_bin = machine_lines(&[]);
        without_bin.retain(|line| !line.starts_with("bin="));
        assert_eq!(
            parse_machine(&machine_answer(&without_bin)).unwrap().1.bin,
            None
        );
        // What is mounted in the daemon's folder: not known only when the
        // script says so; an older script's answer, without the line,
        // reads as known.
        assert!(!machine(&["mounts=unknown"]).mounts_known);
        for mounts in [
            "mounts=known",
            "mounts=",
            "mounts=Unknown",
            "mounts=unknown ",
        ] {
            assert!(machine(&[mounts]).mounts_known, "{mounts}");
        }
        // A reading that is neither 1 nor 0 is none.
        let odd = machine(&[
            "writable=yes",
            "linger=2",
            "logout_kill=b true",
            "user_manager=",
            "port_listening= 1",
        ]);
        assert_eq!(
            [
                odd.writable,
                odd.lingers,
                odd.ends_processes_at_logout,
                odd.user_manager,
                odd.port_listening
            ],
            [None; 5]
        );
        // Lines that end in CR LF read the same.
        let crlf = machine_answer(&machine_lines(&[])).replace('\n', "\r\n");
        assert_eq!(parse_machine(&crlf).unwrap().1, machine(&[]));

        // No marker of the machine's own: the check ran, the rest did not.
        let mut only_the_check = machine_answer(&[]);
        only_the_check = only_the_check.replace("smithagents_machine=1\n", "");
        assert!(matches!(
            parse_machine(&only_the_check),
            Err(RemoteError::BadAnswer(_))
        ));
        // No check at all.
        assert_eq!(
            parse_machine("bash: sh: not found\n"),
            Err(RemoteError::NoCheck)
        );
        // What the script always prints must be there, and be 0 or 1.
        for key in ["tar", "home_exists", "timeout"] {
            let mut lines = machine_lines(&[]);
            lines.retain(|line| !line.starts_with(&format!("{key}=")));
            assert!(
                matches!(
                    parse_machine(&machine_answer(&lines)),
                    Err(RemoteError::BadAnswer(_))
                ),
                "{key}"
            );
            let odd = format!("{key}=yes");
            assert!(
                matches!(
                    parse_machine(&machine_answer(&machine_lines(&[&odd]))),
                    Err(RemoteError::BadAnswer(_))
                ),
                "{key}"
            );
        }
        // A key given twice keeps its first value.
        let mut twice = machine_lines(&["tar=1"]);
        twice.push("tar=0");
        assert!(parse_machine(&machine_answer(&twice)).unwrap().1.tar);
    }

    /// The entries of a `bin` that are not SmithAgents' own: every
    /// `bin_other=` line is read, not only the first, five kept at most, each
    /// cleaned and cut as the other machine's words are, and one with nothing
    /// left dropped; the count is the machine's when it is digits alone, else
    /// the names'. They are read for a `bin` that is not SmithAgents' own,
    /// and only with its `bin_daemon`; what they stop a copy with follows.
    #[test]
    fn the_stray_entries_are_read_cleaned_and_bounded() {
        let long = format!("\u{1b}[31m{}", "l".repeat(295));
        assert_eq!(long.chars().count(), 300);
        let long_line = format!("bin_other={long}");
        let strays = |changes: &[&str]| -> Option<BinOthers> {
            let mut lines = machine_lines(&["bin=other"]);
            lines.extend(changes);
            parse_machine(&machine_answer(&lines)).unwrap().1.bin_others
        };
        let six = [
            "bin_other=.DS_Store",
            long_line.as_str(),
            "bin_other=notes",
            "bin_other=tool",
            "bin_other=two  words",
            "bin_other=sixth",
        ];
        let names: Vec<String> = vec![
            ".DS_Store".into(),
            format!("[31m{}\u{2026}", "l".repeat(59)),
            "notes".into(),
            "tool".into(),
            "two words".into(),
        ];
        assert_eq!(names[1].chars().count(), 64);
        let mut answer = vec!["bin_daemon=1", "bin_others=7"];
        answer.extend(six);
        assert_eq!(
            strays(&answer),
            Some(BinOthers {
                has_daemon: true,
                names: names.clone(),
                count: 7
            })
        );
        // A count that is not digits alone is the names' count; one below
        // the names is the names'.
        for count in [
            "bin_others=x",
            "bin_others= 7",
            "bin_others=-1",
            "bin_others=1",
        ] {
            let mut answer = vec!["bin_daemon=0", count];
            answer.extend(six);
            assert_eq!(
                strays(&answer),
                Some(BinOthers {
                    has_daemon: false,
                    names: names.clone(),
                    count: 5
                }),
                "{count}"
            );
        }
        let mut no_count = vec!["bin_daemon=1"];
        no_count.extend(six);
        assert_eq!(strays(&no_count).map(|others| others.count), Some(5));
        // A name with nothing left of it is counted, and not kept.
        assert_eq!(
            strays(&[
                "bin_daemon=1",
                "bin_others=2",
                "bin_other=\u{7}\u{202e}",
                "bin_other=kept"
            ]),
            Some(BinOthers {
                has_daemon: true,
                names: vec!["kept".into()],
                count: 2
            })
        );
        // No bin_daemon line, or one that is neither 1 nor 0: none read.
        let mut without_daemon = vec!["bin_others=7"];
        without_daemon.extend(six);
        assert_eq!(strays(&without_daemon), None);
        let mut odd_daemon = vec!["bin_daemon=yes", "bin_others=7"];
        odd_daemon.extend(six);
        assert_eq!(strays(&odd_daemon), None);
        // A `bin` that is SmithAgents' own, or none, has no such entries,
        // whatever lines follow.
        for bin in ["bin=ours", "bin=none", "bin="] {
            let mut lines = machine_lines(&[bin]);
            lines.extend(&answer);
            let machine = parse_machine(&machine_answer(&lines)).unwrap().1;
            assert_eq!(machine.bin_others, None, "{bin}");
        }

        // What they stop a copy with.
        let mut lines = machine_lines(&["bin=other"]);
        lines.extend(&answer);
        let mut machine = parse_machine(&machine_answer(&lines)).unwrap().1;
        let read = machine.bin_others.clone();
        assert_eq!(
            machine.bin_refusal(),
            Some(RemoteError::StrayInBin { names, count: 7 })
        );
        machine.bin_others.as_mut().unwrap().has_daemon = false;
        assert_eq!(machine.bin_refusal(), Some(RemoteError::ForeignBin));
        machine.bin_others = None;
        assert_eq!(machine.bin_refusal(), Some(RemoteError::ForeignBin));
        machine.bin_others = read;
        for bin in [Some(BinFolder::Ours), Some(BinFolder::Absent), None] {
            machine.bin = bin;
            assert_eq!(machine.bin_refusal(), None, "{bin:?}");
        }
    }

    /// The machine's own lines are read after its last marker: a lockfile
    /// of more than one line (or a login script) that prints a marker and
    /// lines of its own before them changes nothing.
    #[test]
    fn only_the_machines_own_lines_are_read() {
        let lines = machine_lines(&[]);
        let honest = parse_machine(&machine_answer(&lines)).unwrap().1;
        let mut out = "smithagents_check=1\nos=Linux\narch=x86_64\nhome=/path/to/home\n\
                       daemon=\nrunning=0\nlock={\"pid\":1}\nsmithagents_machine=1\ntar=1\n\
                       home_exists=1\nwritable=0\ntimeout=0\nlinger=1\n"
            .to_owned();
        out.push_str("smithagents_machine=1\n");
        for line in &lines {
            out.push_str(line);
            out.push('\n');
        }
        assert_eq!(parse_machine(&out).unwrap().1, honest);
    }

    #[test]
    fn the_tools_say_where_they_are_and_their_versions() {
        let tools = parse_tools(&tools_answer(&[
            ("git", "/usr/bin/git", "git version 2.43.0"),
            (
                "claude",
                "/path/to/home/.local/bin/claude",
                "2.1.332 (Claude Code)",
            ),
            // Found, and no version said.
            ("agy", "/path/to/home/.local/bin/agy", ""),
        ]))
        .unwrap();
        assert_eq!(
            tools,
            Tools::default()
                .with(
                    Tool::Git,
                    ToolFound {
                        path: "/usr/bin/git".into(),
                        version_line: Some("git version 2.43.0".into())
                    }
                )
                .with(
                    Tool::ClaudeCode,
                    ToolFound {
                        path: "/path/to/home/.local/bin/claude".into(),
                        version_line: Some("2.1.332 (Claude Code)".into())
                    }
                )
                .with(
                    Tool::Agy,
                    ToolFound {
                        path: "/path/to/home/.local/bin/agy".into(),
                        version_line: None
                    }
                )
        );
        assert_eq!(tools.get(Tool::Mise), None);
        assert_eq!(tools.get(Tool::Codex), None);
        // The last marker's lines: a login script's noise cannot stand in.
        let noisy = format!(
            "smithagents_tools=1\ngit=/path/to/fake/git\ngit_version=9.9.9\n{}",
            tools_answer(&[])
        );
        assert_eq!(parse_tools(&noisy).unwrap(), Tools::default());
        assert!(matches!(
            parse_tools("Welcome to the box\n"),
            Err(RemoteError::BadAnswer(_))
        ));
        // Each tool's own line must be there.
        let without_codex = tools_answer(&[]).replace("codex=\n", "");
        assert!(matches!(
            parse_tools(&without_codex),
            Err(RemoteError::BadAnswer(_))
        ));
        // The names and their order.
        assert_eq!(
            Tool::ALL.map(Tool::command),
            ["git", "mise", "claude", "agy", "codex"]
        );
        assert_eq!(
            Tool::ALL.map(Tool::shown),
            ["git", "mise", "Claude Code", "agy", "Codex"]
        );
        assert_eq!(
            Tool::AGENT_PROGRAMS,
            [Tool::ClaudeCode, Tool::Agy, Tool::Codex]
        );
    }

    #[test]
    fn a_connection_of_its_own_is_its_line() {
        assert_eq!(parse_own_connection("smithagents_alone=1\n"), Ok(()));
        assert_eq!(
            parse_own_connection("Welcome to the box\r\nsmithagents_alone=1\r\n"),
            Ok(())
        );
        for bad in [
            "",
            "Welcome\n",
            "echo smithagents_alone=1\n",
            "smithagents_alone=0\n",
        ] {
            assert!(
                matches!(parse_own_connection(bad), Err(RemoteError::BadAnswer(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn what_the_machine_prints_is_cleaned_and_bounded() {
        let word = "w".repeat(1024 * 1024);
        let hostile = format!("a\u{1b}[31mb\u{202e}c\u{2028}d\u{7}e {word}");
        let shell = format!("login_shell={hostile}");
        let machine = parse_machine(&machine_answer(&machine_lines(&[&shell])))
            .unwrap()
            .1;
        let path = format!("/{}", "p".repeat(1999));
        let found: Vec<(&str, &str, &str)> = Tool::ALL
            .iter()
            .map(|tool| (tool.command(), path.as_str(), hostile.as_str()))
            .collect();
        let tools = parse_tools(&tools_answer(&found)).unwrap();
        let mut shown = vec![machine.login_shell.unwrap()];
        for tool in Tool::ALL {
            let found = tools.get(tool).unwrap();
            assert_eq!(found.path.chars().count(), 1024, "{tool:?}");
            shown.push(found.version_line.clone().unwrap());
        }
        for text in shown {
            assert!(
                text.chars().count() <= 200,
                "{} characters",
                text.chars().count()
            );
            assert!(
                !text.chars().any(smithagents_core::text::hidden),
                "{:?}",
                &text[..40]
            );
            assert!(text.starts_with("a [31mb c d e w"), "{:?}", &text[..40]);
        }
    }

    #[test]
    fn a_tools_version_is_its_first_version_word() {
        let version = |line: Option<&str>| {
            let found = ToolFound {
                path: "/path/to/tool".into(),
                version_line: line.map(str::to_owned),
            };
            found.version().map(str::to_owned)
        };
        for (line, expected) in [
            ("2.1.332 (Claude Code)", "2.1.332"),
            ("git version 2.43.0", "2.43.0"),
            ("mise 2026.10.19 macos-arm64 (2026-10-19)", "2026.10.19"),
            ("codex-cli 0.151.0", "0.151.0"),
            ("1.5.18", "1.5.18"),
            ("tool (1.2.3)", "tool (1.2.3)"),
            ("tool 1.2.3), built", "1.2.3"),
            ("tool 4.5.6, built", "4.5.6"),
            ("unknown build", "unknown build"),
            ("build 42", "build 42"),
        ] {
            assert_eq!(version(Some(line)).as_deref(), Some(expected), "{line}");
        }
        assert_eq!(version(None), None);

        // A tool's path is never in a Debug text: not the tool's, not the
        // tools', not the whole check's.
        let path = "/path/to/secret-place/bin/claude";
        let found = ToolFound {
            path: path.into(),
            version_line: Some("2.1.332 (Claude Code)".into()),
        };
        let tools = Tools::default().with(Tool::ClaudeCode, found.clone());
        let (check, machine) = parse_machine(&machine_answer(&machine_lines(&[]))).unwrap();
        let check = MachineCheck {
            check,
            machine,
            tools: Ok(tools.clone()),
            own_connection: Ok(()),
        };
        for shown in [
            format!("{found:?}"),
            format!("{found:#?}"),
            format!("{tools:?}"),
            format!("{check:?}"),
            format!("{check:#?}"),
        ] {
            assert!(!shown.contains("secret-place"), "{shown}");
            assert!(shown.contains("2.1.332"), "{shown}");
        }
    }
}
