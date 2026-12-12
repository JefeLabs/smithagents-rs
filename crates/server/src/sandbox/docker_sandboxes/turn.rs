//! A turn's pieces: the sandbox's start, its key and custom secrets given on
//! standard input, the program's `exec`, and its stderr sorted.
//!
//! A value reaches sbx on standard input only, never on a command line, and
//! nothing sbx says is logged: its stderr names host paths and accounts.

use std::path::{Path, PathBuf};

use smithagents_core::agent::Isolation;
use smithagents_core::ids::AgentId;

use super::create::{exited_zero, failure_line, line_of, start_args};
use super::env::SbxConfig;
use super::runner::{call_sbx, SbxCall, SbxCallError, SbxOut, SbxOutput, Wiped, SBX_CALL_FOR};
use super::state::AgentFile;
use crate::repo_lock::RepoLocks;
use crate::sandbox::routes::InjectRoute;
use crate::sandbox::strands_box::profile::id12;
use crate::sandbox::{SandboxCode, SandboxRefusal, SandboxedAgent, StderrLine, StderrSorter};

/// The longest sentence a failure takes from sbx's error line.
const SENTENCE_MAX: usize = 300;

/// How the program inside begins its refusal of a long option it does not
/// know (Claude Code's `error: unknown option '--<name>'`).
const PROGRAM_REFUSED_OPTION: &str = "error: unknown option '--";

/// The most of `set-custom`'s answer that is read: it holds the placeholder.
const CUSTOM_OUT_MAX: usize = 64 * 1024;

/// The longest placeholder that is taken, in bytes.
const PLACEHOLDER_MAX: usize = 128;

/// The key the program inside is given: shaped like one, never a secret. sbx's
/// proxy swaps it for the real key on the way out.
pub const SBX_KEY_STAND_IN: &str = "sk-ant-api03-smithagents-stand-in";

/// The variable the program reads its key from.
pub const KEY_VARIABLE: &str = "ANTHROPIC_API_KEY";

/// Said for a turn that ended 127 with no error line of sbx's.
pub const NO_CLAUDE: &str =
    "This agent's sandbox has no claude. Close the agent and make a new one.";

/// `exec`: the program `claude` in `work`, with the stand-in key, each
/// placeholder, each plain name copied from the client's environment, and the
/// program's own arguments.
#[must_use]
pub fn exec_args(
    name: &str,
    work: &Path,
    placeholders: &[(String, String)],
    plain: &[String],
    program_args: Vec<String>,
) -> Vec<String> {
    let mut words = vec![
        "--no-input".to_owned(),
        "exec".to_owned(),
        "-i".to_owned(),
        "-w".to_owned(),
        work.to_string_lossy().into_owned(),
        "-e".to_owned(),
        format!("{KEY_VARIABLE}={SBX_KEY_STAND_IN}"),
    ];
    for (variable, placeholder) in placeholders {
        words.push("-e".to_owned());
        words.push(format!("{variable}={placeholder}"));
    }
    for variable in plain {
        words.push("-e".to_owned());
        words.push(variable.clone());
    }
    words.extend([name.to_owned(), "--".to_owned(), "claude".to_owned()]);
    words.extend(program_args);
    words
}

/// `secret set-custom` for one inject route; the value is given on stdin.
/// No `--header`: sbx's own shape is the one that was run.
#[must_use]
pub fn set_custom_args(name: &str, route: &InjectRoute, id: AgentId) -> Vec<String> {
    let mut words = vec![
        "--no-input".to_owned(),
        "secret".to_owned(),
        "set-custom".to_owned(),
        "--sandbox".to_owned(),
        name.to_owned(),
    ];
    for host in &route.hosts {
        words.push("--host".to_owned());
        words.push(host.clone());
    }
    words.extend([
        "--env".to_owned(),
        route.variable.clone(),
        "--placeholder".to_owned(),
        format!("sa-{}-{{rand}}", id12(id)),
        "--value-stdin".to_owned(),
    ]);
    words
}

/// The placeholder sbx printed, only in the shape the daemon asked for: it
/// begins `sa-<id12>-`, holds only ASCII letters, digits, `-` and `_`, and is
/// at most 128 bytes.
#[must_use]
pub fn placeholder_of(stdout: &str, id: AgentId) -> Option<String> {
    let said = stdout
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Generated placeholder:"))?
        .trim();
    let shaped = said.starts_with(&format!("sa-{}-", id12(id)))
        && said.len() <= PLACEHOLDER_MAX
        && said
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    shaped.then(|| said.to_owned())
}

/// The folder the program works in: the repository's path for a worktree
/// agent (the clone sits at the host path inside), else the agent's folder.
#[must_use]
pub fn work_folder(agent: &SandboxedAgent) -> &Path {
    if agent.isolation == Isolation::Worktree {
        &agent.repository
    } else {
        &agent.folder
    }
}

/// The refusal of a step: `<what>: LINE.`, or `<what>.` with no line.
pub(super) fn refused(what: &str, line: &str) -> SandboxRefusal {
    let sentence = if line.is_empty() {
        format!("{what}.")
    } else {
        format!("{what}: {line}.")
    };
    SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence,
    }
}

pub(super) const START_FAILED: &str = "Docker Sandboxes could not start this agent's sandbox";
const KEY_FAILED: &str = "Docker Sandboxes could not give this agent's sandbox its key";

/// One call of sbx for a turn's piece, run in the daemon's home with sbx's
/// environment.
async fn call(
    file: &Path,
    config: &SbxConfig,
    args: Vec<String>,
    stdin: Option<Wiped<Vec<u8>>>,
    stdout: SbxOut,
) -> Result<SbxOutput, SbxCallError> {
    call_sbx(
        file,
        SbxCall {
            args,
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin,
            stdout,
            timeout: SBX_CALL_FOR,
        },
    )
    .await
}

/// Starts the sandbox: `run -d`, under the repository's lock for a worktree
/// agent.
///
/// # Errors
/// `SetupFailed`: the sandbox did not answer in time, sbx refused, or the
/// repository stayed busy with another sandbox (nothing is run then).
pub async fn start_sandbox(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
) -> Result<(), SandboxRefusal> {
    start_saying_if_run(file, config, locks, state)
        .await
        .map_err(|(refusal, _)| refusal)
}

/// As [`start_sandbox`]; a refusal comes with whether `sbx run` was run
/// (false: the repository stayed busy and nothing was run). A start that was
/// run and refused or cut may have begun the sandbox.
///
/// # Errors
/// As [`start_sandbox`].
pub(super) async fn start_saying_if_run(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
) -> Result<(), (SandboxRefusal, bool)> {
    let held = match &state.repository {
        Some(repository) => Some(
            locks
                .lock_within(repository, config.repo_wait)
                .await
                .ok_or_else(|| {
                    (
                        refused(START_FAILED, "its repository is busy with another sandbox"),
                        false,
                    )
                })?,
        ),
        None => None,
    };
    let answer = call(file, config, start_args(&state.name), None, SbxOut::Drop).await;
    drop(held);
    if exited_zero(&answer) {
        Ok(())
    } else {
        Err((
            refused(START_FAILED, &failure_line(&answer, config.env.user_home())),
            true,
        ))
    }
}

/// What `secret set` is given on stdin: the key and a newline.
fn key_bytes(key: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(key.len() + 1);
    bytes.extend_from_slice(key.as_bytes());
    bytes.push(b'\n');
    bytes
}

/// Gives the sandbox the agent's key: on stdin, with a newline. Only the
/// stdin copy is zeroed: the key itself lives in the agent's environment for
/// the process's life, and the caller's own copy is the caller's.
///
/// # Errors
/// `SetupFailed` for an empty key (nothing is run), a refusal or a time-out.
pub async fn give_key(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    key: &str,
) -> Result<(), SandboxRefusal> {
    if key.is_empty() {
        return Err(refused(KEY_FAILED, "no key was given"));
    }
    let args = super::runner::args(&["secret", "set", "anthropic", "--sandbox", name]);
    let stdin = Wiped::new(key_bytes(key));
    let answer = call(file, config, args, Some(stdin), SbxOut::Drop).await;
    if exited_zero(&answer) {
        Ok(())
    } else {
        Err(refused(
            KEY_FAILED,
            &failure_line(&answer, config.env.user_home()),
        ))
    }
}

/// Sets one custom secret and returns its placeholder; `None` for a refusal,
/// a time-out or a placeholder that is not in the asked shape.
pub async fn set_custom(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    id: AgentId,
    route: &InjectRoute,
    value: &str,
) -> Option<String> {
    let stdin = Wiped::new(value.as_bytes().to_vec());
    let answer = call(
        file,
        config,
        set_custom_args(name, route, id),
        Some(stdin),
        SbxOut::Keep {
            max: CUSTOM_OUT_MAX,
        },
    )
    .await
    .ok()
    .filter(|out| out.code == Some(0))?;
    // The answer is read for the placeholder only and then dropped.
    placeholder_of(&String::from_utf8_lossy(&answer.stdout), id)
}

/// Sorts one turn's stderr: sbx's progress lines are dropped, its first error
/// line is the turn's sentence.
pub struct SbxSorter {
    error: Option<String>,
    after_error: bool,
    user_home: Option<PathBuf>,
}

impl SbxSorter {
    /// A sorter that writes the person's home as `~`.
    #[must_use]
    pub fn new(user_home: Option<PathBuf>) -> SbxSorter {
        SbxSorter {
            error: None,
            after_error: false,
            user_home,
        }
    }
}

impl StderrSorter for SbxSorter {
    fn line(&mut self, line: &str) -> StderrLine {
        if line.trim_start().starts_with(['✓', '○']) {
            return StderrLine::Dropped;
        }
        // The program's refusal of one of its long options is the program's
        // line, kept in the tail: the harness reads it there and says it in
        // the daemon's words. Any other `error: ` line is sbx's.
        if line.starts_with("error: ") && !line.starts_with(PROGRAM_REFUSED_OPTION) {
            self.after_error = true;
            if self.error.is_none() {
                let text = line_of(line, self.user_home.as_deref(), SENTENCE_MAX);
                self.error = Some(text)
                    .filter(|text| !text.is_empty())
                    .map(|text| format!("Docker Sandboxes could not run the agent: {text}."));
            }
            return StderrLine::ToolError;
        }
        if self.after_error && line.starts_with("  ") {
            return StderrLine::Dropped;
        }
        self.after_error = false;
        StderrLine::Program
    }

    fn sentence(&self) -> Option<String> {
        self.error.clone()
    }
}

/// The sentence for a turn's exit status, when sbx says nothing more.
#[must_use]
pub fn exit_sentence(code: i32) -> Option<&'static str> {
    (code == 127).then_some(NO_CLAUDE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::docker_sandboxes::runner::args;
    use smithagents_core::sandbox::RouteHeader;

    fn an_id() -> AgentId {
        AgentId(
            uuid::Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef")
                .unwrap_or_else(|e| panic!("{e}")),
        )
    }

    #[test]
    fn the_key_s_bytes_are_built_in_a_buffer_sized_up_front() {
        // A key of 20 bytes: growing a buffer from nothing leaves a freed,
        // unzeroed copy of it behind; one sized up front never does.
        let key = "k".repeat(20);
        let bytes = key_bytes(&key);
        assert_eq!(bytes.len(), 21);
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert!(bytes.starts_with(key.as_bytes()));
        assert_eq!(bytes.capacity(), key.len() + 1);
    }

    #[test]
    fn the_turn_s_exec_list_is_exact() {
        let placeholders = [("GH_TOKEN".to_owned(), "sa-0123456789ab-0a1b2c".to_owned())];
        let plain = ["LOG_LEVEL".to_owned()];
        let program = vec![
            "-p".to_owned(),
            "--output-format".to_owned(),
            "stream-json".to_owned(),
        ];
        assert_eq!(
            exec_args(
                "sa-0a1b2c-0123456789ab",
                Path::new("/path/to/alpha"),
                &placeholders,
                &plain,
                program
            ),
            args(&[
                "exec",
                "-i",
                "-w",
                "/path/to/alpha",
                "-e",
                "ANTHROPIC_API_KEY=sk-ant-api03-smithagents-stand-in",
                "-e",
                "GH_TOKEN=sa-0123456789ab-0a1b2c",
                "-e",
                "LOG_LEVEL",
                "sa-0a1b2c-0123456789ab",
                "--",
                "claude",
                "-p",
                "--output-format",
                "stream-json"
            ])
        );
    }

    #[test]
    fn a_custom_secret_s_list_is_exact_and_names_no_value() {
        let route = InjectRoute {
            variable: "GH_TOKEN".into(),
            hosts: vec!["api.github.com".into(), "uploads.github.com".into()],
            header: RouteHeader::Bearer,
        };
        assert_eq!(
            set_custom_args("sa-0a1b2c-0123456789ab", &route, an_id()),
            args(&[
                "secret",
                "set-custom",
                "--sandbox",
                "sa-0a1b2c-0123456789ab",
                "--host",
                "api.github.com",
                "--host",
                "uploads.github.com",
                "--env",
                "GH_TOKEN",
                "--placeholder",
                "sa-0123456789ab-{rand}",
                "--value-stdin"
            ])
        );
    }

    #[test]
    fn a_placeholder_is_read_only_in_its_own_shape() {
        let id = an_id();
        let out = "Created custom secret sa-0123456789ab-0a1b2c for target api.github.com env GH_TOKEN (sa-0a1b2c-0123456789ab)\nGenerated placeholder:  sa-0123456789ab-0a1b2c\n";
        assert_eq!(
            placeholder_of(out, id).as_deref(),
            Some("sa-0123456789ab-0a1b2c")
        );
        let long = format!(
            "Generated placeholder:  sa-0123456789ab-{}\n",
            "a".repeat(120)
        );
        assert_eq!(
            placeholder_of(&long, id),
            None,
            "a placeholder over 128 bytes"
        );
        for bad in [
            "Generated placeholder:  other-0a1b2c\n",
            "Generated placeholder:  sa-0123456789ab-0a 1b\n",
            "Generated placeholder:  sa-0123456789ab-$(x)\n",
            "",
        ] {
            assert_eq!(placeholder_of(bad, id), None, "{bad}");
        }
    }

    #[test]
    fn the_sorter_drops_sbx_s_lines_and_says_its_error() {
        let mut s = SbxSorter::new(Some(PathBuf::from("/path/to/home")));
        assert_eq!(
            s.line("✓ sandbox sa-0a1b2c-0123456789ab — started"),
            StderrLine::Dropped
        );
        assert_eq!(s.line("  ○ mount"), StderrLine::Dropped);
        assert_eq!(s.line("a line of the program's"), StderrLine::Program);
        assert_eq!(
            s.line("error: could not reach /path/to/home/.sbx/sock"),
            StderrLine::ToolError
        );
        assert_eq!(s.line("  try: sbx login"), StderrLine::Dropped);
        assert_eq!(s.line("error: a second one"), StderrLine::ToolError);
        assert_eq!(
            s.sentence().as_deref(),
            Some("Docker Sandboxes could not run the agent: could not reach ~/.sbx/sock.")
        );
        // Two spaces right after a program line are the program's.
        let mut s = SbxSorter::new(None);
        assert_eq!(s.line("a line"), StderrLine::Program);
        assert_eq!(s.line("  indented, the program's"), StderrLine::Program);
        assert_eq!(s.sentence(), None);
        assert_eq!(exit_sentence(127), Some(NO_CLAUDE));
        assert_eq!(exit_sentence(1), None);
    }

    #[test]
    fn the_sorter_keeps_the_program_s_refused_option() {
        let mut s = SbxSorter::new(None);
        assert_eq!(
            s.line("error: unknown option '--tools'"),
            StderrLine::Program
        );
        assert_eq!(s.sentence(), None);
        // Any other error line is still sbx's.
        assert_eq!(s.line("error: something sbx says"), StderrLine::ToolError);
    }

    #[test]
    fn the_program_works_in_the_repository_for_a_worktree_agent_and_in_the_folder_for_a_folder_one()
    {
        use crate::sandbox::SandboxedAgent;
        use smithagents_core::agent::AgentProgram;
        use smithagents_core::sandbox::{AgentSandbox, SandboxKind};
        let agent = |isolation| SandboxedAgent {
            id: an_id(),
            kind: SandboxKind::DockerSandboxes,
            sandbox: AgentSandbox {
                provider: SandboxKind::DockerSandboxes,
                policy: None,
            },
            isolation,
            program: AgentProgram::ClaudeCode,
            folder: PathBuf::from("/path/to/home/sandboxes/an-agent"),
            repository: PathBuf::from("/path/to/alpha"),
            branch: None,
            tool: PathBuf::from("/path/to/sbx"),
            fixed_env: Vec::new(),
            made_with: None,
        };
        assert_eq!(
            work_folder(&agent(Isolation::Worktree)),
            Path::new("/path/to/alpha")
        );
        assert_eq!(
            work_folder(&agent(Isolation::Folder)),
            Path::new("/path/to/home/sandboxes/an-agent")
        );
    }
}
