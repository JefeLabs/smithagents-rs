//! Harness that drives the `claude` CLI as a child process.
//!
//! It holds what is Claude Code's own: its two command lines, the parser of
//! its lines and what a refused option means. The process itself (starting
//! it, reading it, the tail of its stderr, ending it) is [`super::run`]'s.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::{ProgramSignIn, SignInRules, CLAUDE_CODE_SIGN_IN};
use tokio::process::{Child, Command};

use super::claude_parser::parse_events;
use super::run::{self, RunParser, STDERR_TAIL};
use super::structured::parse_cli_result;
use super::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use crate::child_env::set_agent_env_from;
use crate::secrets::AgentEnv;

/// Claude Code's sign-in rule alone, from the built constant: the set the
/// harness builds its environment with until the manifests' rules are
/// handed to it.
fn claude_code_rules() -> &'static SignInRules {
    static RULES: OnceLock<SignInRules> = OnceLock::new();
    RULES.get_or_init(|| {
        SignInRules::new(vec![ProgramSignIn::from_rule(
            AgentProgram::ClaudeCode,
            &CLAUDE_CODE_SIGN_IN,
        )])
        .expect("one rule shares no name with itself")
    })
}

/// What the runner's messages and log lines call Claude Code
/// (`claude exited with …`).
const WORD: &str = "claude";

/// Claude Code's lines, each through [`parse_events`]; its end adds nothing.
struct ClaudeLines;

impl RunParser for ClaudeLines {
    fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String> {
        parse_events(line).map_err(|e| e.to_string())
    }

    fn end(&mut self) -> Vec<HarnessEvent> {
        Vec::new()
    }
}

/// Runs turns by spawning the Claude Code CLI at `bin`.
#[derive(Debug, Clone)]
pub struct ClaudeCodeHarness {
    pub bin: PathBuf,
}

/// The command line of a turn. `-p` is a flag: the prompt itself is written
/// to claude's stdin, so a prompt starting with `-` is never read as an
/// option and its size is not bounded by the argv limit.
fn build_args(req: &TurnRequest) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--dangerously-skip-permissions",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    if let Some(id) = &req.resume_session_id {
        args.extend(["--resume".into(), id.clone()]);
    }
    if let Some(m) = &req.model {
        args.extend(["--model".into(), m.clone()]);
    }
    if let Some(s) = &req.system_prompt_append {
        args.extend(["--append-system-prompt".into(), s.clone()]);
    }
    args
}

/// What a structured run is given for that run alone (`--settings`): the
/// program's file tools refuse a read outside the working folder, in every
/// permission mode.
const STRUCTURED_SETTINGS: &str = r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#;

/// The oldest Claude Code that has every option of the structured command
/// line (`--permission-prompts`, 2.1.259). Another roadmap part's
/// minimum-version check for Claude Code is at least this.
pub const MIN_STRUCTURED_VERSION: &str = "2.1.259";

/// The options a structured command line can hold ([`build_structured_args`]),
/// the only names a refusal is matched against ([`refused_option`]).
const STRUCTURED_OPTIONS: [&str; 11] = [
    "--output-format",
    "--json-schema",
    "--restricted",
    "--permission-mode",
    "--permission-prompts",
    "--settings",
    "--no-session-persistence",
    "--strict-mcp-config",
    "--tools",
    "--model",
    "--append-system-prompt",
];

/// How a refusal of an option begins, as a real run of Claude Code 2.1.332
/// printed it for an option it does not know (exit 1, nothing on stdout):
/// `error: unknown option '--<name>'`.
const UNKNOWN_OPTION: &str = "error: unknown option '";

/// How long reading `<program> --version` may take.
const VERSION_WAIT: Duration = Duration::from_secs(10);

/// The command line of a structured run (prompt on stdin, as for turns). It
/// holds the run to [`StructuredRequest`]'s limit: the run reads only inside
/// its working folder, `req.cwd`, the one folder it is given (no
/// `--add-dir`). Three things refuse a read outside it, each on its own, and
/// none of them asks:
///
/// - `--restricted` confines the built-in file tools to the working
///   directories and loads no user, project or local settings file, so
///   neither the owner's settings nor the repository's can add a directory,
///   an allow rule, a hook or a plugin to the run. It refuses the
///   permission bypass, which the run is not given.
/// - `--settings` gives the run [`STRUCTURED_SETTINGS`]: the file tools
///   refuse a read outside the working folder in every permission mode.
/// - `--permission-mode dontAsk` and `--permission-prompts none` deny at
///   once every call that would otherwise ask, and a read outside the
///   working folder is one that asks.
///
/// `--tools` limits only the built-in tools. MCP servers from the user's
/// config or plugins would still load, so `--strict-mcp-config` (with no
/// `--mcp-config`) loads none: a structured run can only use the tools it
/// lists. Chat turns keep them, and their command line ([`build_args`]).
///
/// This is the only command line a structured run is given. A program that
/// refuses one of its options fails the run: nothing is tried in its place,
/// with fewer options, the bypass or another folder. It needs Claude Code
/// [`MIN_STRUCTURED_VERSION`] or later; a program that refuses an option is
/// told older ([`HarnessError::ProgramTooOld`]) only when its version says
/// so, and otherwise lacks that option
/// ([`HarnessError::ProgramLacksOption`]).
fn build_structured_args(req: &StructuredRequest) -> Vec<String> {
    let mut args: Vec<String> = ["-p", "--output-format", "json", "--json-schema"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    args.push(req.schema.to_string());
    args.extend(
        [
            "--restricted",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--settings",
            STRUCTURED_SETTINGS,
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
        ]
        .map(str::to_owned),
    );
    args.push(req.allowed_tools.join(","));
    if let Some(m) = &req.model {
        args.extend(["--model".into(), m.clone()]);
    }
    if let Some(s) = &req.system_prompt_append {
        args.extend(["--append-system-prompt".into(), s.clone()]);
    }
    args
}

/// The option of `args` the program refused as unknown: the first line of
/// `stderr_tail` that begins as the real refusal does ([`UNKNOWN_OPTION`]),
/// with a long option, `--<name>`, up to the closing quote, that is one of
/// `args`' own options ([`STRUCTURED_OPTIONS`]). The name given back is the
/// daemon's own text, never the program's. Asked only of a run that failed
/// with nothing usable on stdout.
fn refused_option(stderr_tail: &str, args: &[String]) -> Option<&'static str> {
    stderr_tail.lines().find_map(|line| {
        let rest = line.strip_prefix(UNKNOWN_OPTION)?;
        let (name, _) = rest.split_once('\'')?;
        if !name.starts_with("--") {
            return None;
        }
        STRUCTURED_OPTIONS
            .into_iter()
            .find(|option| *option == name && args.iter().any(|arg| arg == option))
    })
}

/// `major.minor.patch` of a version, as numbers.
type Version = (u64, u64, u64);

/// The version a `--version` line begins with (`2.1.332 (Claude Code)`):
/// three numbers separated by dots, then a blank or nothing. None for any
/// other line.
fn version_of(line: &str) -> Option<Version> {
    let word = line.split_whitespace().next()?;
    let mut parts = word.split('.').map(|part| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

impl ClaudeCodeHarness {
    /// claude with `args` in `cwd`, as the runner starts every program
    /// ([`run::command`]: its stdio piped, killed when dropped, leading a
    /// process group of its own), and given the agent's
    /// environment `env` under Claude Code's sign-in rule: no plugin secret,
    /// and only the sign-in `env` assigns when it assigns one. The daemon's
    /// environment is read once, here (see [`Self::command_from`]).
    fn command(&self, args: Vec<String>, cwd: &Path, env: &AgentEnv) -> Command {
        self.command_from(args, cwd, env, std::env::vars_os())
    }

    /// [`Self::command`] from `snapshot`, the daemon's environment as read
    /// by the caller (see [`set_agent_env_from`]).
    fn command_from(
        &self,
        args: Vec<String>,
        cwd: &Path,
        env: &AgentEnv,
        snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Command {
        let mut cmd = run::command(&self.bin, args, cwd);
        set_agent_env_from(
            &mut cmd,
            snapshot,
            env,
            AgentProgram::ClaudeCode,
            claude_code_rules(),
            &[],
        );
        cmd
    }

    /// The program's version, from `<program> --version` in `cwd` with
    /// `env`, which starts no run and spends nothing: the first line it
    /// prints, when it exits with success within [`VERSION_WAIT`] and that
    /// line begins with a version ([`version_of`]). None otherwise. What it
    /// printed is never kept or logged.
    async fn version(&self, cwd: &Path, env: &AgentEnv) -> Option<Version> {
        let mut cmd = self.command(vec!["--version".into()], cwd, env);
        cmd.stdin(Stdio::null());
        // kill_on_drop: a program that does not answer in time is killed.
        let out = match tokio::time::timeout(VERSION_WAIT, cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => out,
            _ => {
                tracing::debug!("the version of claude could not be read");
                return None;
            }
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let version = version_of(text.lines().next().unwrap_or_default());
        if version.is_none() {
            tracing::debug!("claude's version line could not be read");
        }
        version
    }

    /// Starts [`Self::command`] ([`run::spawn`]: a folder that is not there
    /// is `MissingCwd`). The command, which holds the values of `env`, is
    /// dropped before this returns.
    async fn spawn(
        &self,
        args: Vec<String>,
        cwd: &Path,
        env: &AgentEnv,
    ) -> Result<Child, HarnessError> {
        run::spawn(self.command(args, cwd, env), cwd, WORD).await
    }
}

#[async_trait]
impl Harness for ClaudeCodeHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let child = self.spawn(build_args(&req), &req.cwd, &req.env).await?;
        Ok(run::turn_events(child, req.prompt, ClaudeLines, WORD))
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        let args = build_structured_args(&req);
        let child = self.spawn(args.clone(), &req.cwd, &req.env).await?;
        let ended = run::run_to_end(child, req.prompt.clone(), req.timeout, WORD).await?;
        let status = ended.status;

        let result = parse_cli_result(&ended.stdout);
        if status.success() || result.is_ok() {
            return result;
        }
        if let Err(HarnessError::Failed(_)) = &result {
            return result;
        }
        // Non-zero exit and nothing usable on stdout.
        let tail = ended.tail().await;
        if let Some(option) = refused_option(&tail, &args) {
            // It refused the command line before the run started. An older
            // program and a newer one that dropped the option print the same
            // line: its version tells them apart. One it cannot read is not
            // called older. Neither error holds what the program printed.
            let minimum = version_of(MIN_STRUCTURED_VERSION).expect("a version");
            let older = self
                .version(&req.cwd, &req.env)
                .await
                .is_some_and(|version| version < minimum);
            return Err(if older {
                HarnessError::ProgramTooOld {
                    program: "Claude Code",
                    needs: MIN_STRUCTURED_VERSION,
                    option,
                }
            } else {
                HarnessError::ProgramLacksOption {
                    program: "Claude Code",
                    option,
                }
            });
        }
        let mut message = format!("{WORD} exited with {status}");
        if !tail.is_empty() {
            message.push_str(&format!("{STDERR_TAIL}{tail}"));
        }
        Err(HarnessError::Failed(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn structured(model: Option<&str>) -> StructuredRequest {
        StructuredRequest {
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            schema: serde_json::json!({"type": "object"}),
            model: model.map(str::to_owned),
            system_prompt_append: None,
            allowed_tools: vec!["Read".into()],
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        }
    }

    fn turn(resume: Option<&str>, model: Option<&str>, append: Option<&str>) -> TurnRequest {
        TurnRequest {
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            resume_session_id: resume.map(str::to_owned),
            model: model.map(str::to_owned),
            system_prompt_append: append.map(str::to_owned),
            env: AgentEnv::default(),
        }
    }

    /// A structured request as the polish passes make it.
    fn polish_like(model: Option<&str>, append: Option<&str>) -> StructuredRequest {
        let mut req = structured(model);
        req.allowed_tools = ["Read", "Grep", "Glob"].map(String::from).to_vec();
        req.system_prompt_append = append.map(str::to_owned);
        req
    }

    #[test]
    fn a_turn_s_command_line_is_what_it_was() {
        let plain = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions",
        ];
        assert_eq!(build_args(&turn(None, None, None)), plain);
        let mut full = plain.to_vec();
        full.extend([
            "--resume",
            "s-1",
            "--model",
            "opus",
            "--append-system-prompt",
            "be brief",
        ]);
        assert_eq!(
            build_args(&turn(Some("s-1"), Some("opus"), Some("be brief"))),
            full
        );
    }

    #[test]
    fn a_structured_command_line_is_what_it_was() {
        let schema = serde_json::json!({"type": "object"}).to_string();
        let plain = [
            "-p",
            "--output-format",
            "json",
            "--json-schema",
            schema.as_str(),
            "--restricted",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--settings",
            r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#,
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "Read,Grep,Glob",
        ];
        assert_eq!(build_structured_args(&polish_like(None, None)), plain);
        let mut full = plain.to_vec();
        full.extend(["--model", "haiku", "--append-system-prompt", "terse"]);
        assert_eq!(
            build_structured_args(&polish_like(Some("haiku"), Some("terse"))),
            full
        );
    }

    #[test]
    fn only_the_recorded_refusal_of_one_of_its_own_options_is_an_unknown_option() {
        let args = build_structured_args(&structured(None));
        for (tail, option) in [
            ("error: unknown option '--restricted'", "--restricted"),
            (
                "a warning\nerror: unknown option '--permission-prompts'",
                "--permission-prompts",
            ),
            (
                "error: unknown option '--strict-mcp-config' (Did you mean --mcp-config?)",
                "--strict-mcp-config",
            ),
        ] {
            assert_eq!(refused_option(tail, &args), Some(option), "{tail}");
        }
        for tail in [
            "",
            "error: the service is busy",
            "error: option '--model <model>' argument missing",
            // Another form, another case, not at the line's start.
            "Error: Unknown option: --permission-prompts",
            "Error: unknown option '--restricted'",
            " error: unknown option '--restricted'",
            "warning: error: unknown option '--restricted'",
            // Not a long option, or no closing quote.
            "error: unknown option '-p'",
            "error: unknown option '--restricted",
            // Not an option of this command line.
            "error: unknown option '--add-dir'",
            "error: unknown option '--model'",
            "error: unknown option '--restricted-more'",
        ] {
            assert_eq!(refused_option(tail, &args), None, "{tail}");
        }
        // `--model` is one when the command line holds it.
        let with_model = build_structured_args(&structured(Some("haiku")));
        assert_eq!(
            refused_option("error: unknown option '--model'", &with_model),
            Some("--model")
        );
        // Every option the command line can hold is one the match knows.
        let mut full = structured(Some("haiku"));
        full.system_prompt_append = Some("terse".into());
        for arg in build_structured_args(&full) {
            if arg.starts_with("--") {
                assert!(STRUCTURED_OPTIONS.contains(&arg.as_str()), "{arg}");
            }
        }
    }

    #[test]
    fn a_version_line_is_read_only_in_its_one_form() {
        assert_eq!(version_of("2.1.332 (Claude Code)"), Some((2, 1, 332)));
        assert_eq!(version_of("2.1.259"), Some((2, 1, 259)));
        assert_eq!(version_of(MIN_STRUCTURED_VERSION), Some((2, 1, 259)));
        for line in [
            "",
            "Claude Code 2.1.332",
            "2.1",
            "2.1.332.4",
            "2.1.x",
            "v2.1.332",
            "2..332",
            "2.1.332-beta",
            "99999999999999999999.1.1",
        ] {
            assert_eq!(version_of(line), None, "{line}");
        }
        assert!(version_of("2.1.200").unwrap() < version_of("2.1.259").unwrap());
        assert!(version_of("2.2.0").unwrap() > version_of("2.1.259").unwrap());
    }

    #[test]
    fn claude_is_given_the_agent_s_environment() {
        use std::ffi::OsStr;

        use smithagents_plugin_host::Secret;

        // The real path, through `std::env::vars_os()`. It changes nothing
        // and looks only at the names it chose: `PATH`, which cargo runs
        // every test with, and its own. What the builder drops is proved
        // below with a snapshot of the test's own.
        let harness = ClaudeCodeHarness {
            bin: PathBuf::from("claude"),
        };
        // Made up.
        let given = AgentEnv::new(vec![(
            "A1_CLAUDE_COMMAND_VAR".into(),
            Secret::new("given-5ecret"),
        )]);
        let cmd = harness.command(vec!["-p".into()], Path::new("."), &given);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |name: &str| envs.get(OsStr::new(name)).copied();
        // Cleared, then built: an inherited variable is one of the
        // command's own entries, and nothing is removed by name.
        assert!(
            envs.contains_key(OsStr::new("PATH")),
            "the daemon's PATH is not among the command's own variables"
        );
        assert!(
            envs.values().all(Option::is_some),
            "nothing is removed by name"
        );
        assert_eq!(
            val("A1_CLAUDE_COMMAND_VAR"),
            Some(Some(OsStr::new("given-5ecret")))
        );
        // A value goes into the environment only, never onto the command line.
        assert!(cmd.as_std().get_args().all(|arg| arg != "given-5ecret"));
    }

    #[test]
    fn claude_is_given_claude_code_s_sign_in_rule() {
        use std::collections::HashMap;
        use std::ffi::{OsStr, OsString};

        use smithagents_plugin_host::Secret;

        // A daemon's environment of the test's own (every value made up):
        // the process's environment is neither read nor changed. A turn and
        // a structured run build their commands alike, through `command`.
        let daemon: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
            ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let harness = ClaudeCodeHarness {
            bin: PathBuf::from("claude"),
        };
        let given = AgentEnv::new(vec![(
            "CLAUDE_CODE_OAUTH_TOKEN".into(),
            Secret::new("assigned-5ecret"),
        )]);
        let cmd = harness.command_from(vec!["-p".into()], Path::new("."), &given, daemon);
        let envs: HashMap<&OsStr, Option<&OsStr>> = cmd.as_std().get_envs().collect();
        // The assigned token, and none of the daemon's sign-in or plugin
        // secret.
        let want: HashMap<&OsStr, Option<&OsStr>> = [
            ("PATH", "/usr/bin"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
            crate::child_env::NO_MISE_INSTALL_ON_RUN,
        ]
        .into_iter()
        .map(|(k, v)| (OsStr::new(k), Some(OsStr::new(v))))
        .collect();
        assert_eq!(envs, want);
    }
}
