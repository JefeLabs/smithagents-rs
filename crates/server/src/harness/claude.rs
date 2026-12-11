//! Harness that drives the `claude` CLI as a child process.
//!
//! It holds what is Claude Code's own: its command lines (a turn's, one for
//! each mode, and a structured run's), the parser of its lines and what a
//! refused option means. The process itself (starting it, reading it, the
//! tail of its stderr, ending it) is [`super::run`]'s.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use futures::stream::BoxStream;
use futures::StreamExt;
use smithagents_core::agent::{is_model_name, AgentProgram, Effort, TurnMode};
use smithagents_core::secrets::{ProgramSignIn, SignInRules, CLAUDE_CODE_SIGN_IN};
use tokio::process::{Child, Command};

use super::claude_parser::parse_events;
use super::run::{self, RunParser, RunShape, STDERR_TAIL};
use super::structured::parse_cli_result;
use super::ContainerRun;
use super::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnPlace,
    TurnRequest,
};
use crate::child_env::{
    colliding_name, container_env, set_agent_env_from, set_engine_env_with, set_sandbox_env,
};
use crate::engine::container::{self, turn_args, ContainerNames};
use crate::engine::guard::{guarded, ContainerGuard};
use crate::programs::{names_of, ProgramBinding, ProgramRun};
use crate::sandbox::SandboxRun;
use crate::secrets::AgentEnv;

/// Claude Code's sign-in rule alone, from the built constant: what
/// [`ClaudeCodeHarness::new`] is given, for the tests that make a harness by
/// hand. The daemon never calls `new`: it builds every harness through
/// [`ClaudeCodeHarness::from_run`], with the manifests' rules.
fn claude_code_rules() -> Arc<SignInRules> {
    static RULES: OnceLock<Arc<SignInRules>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            Arc::new(
                SignInRules::new(vec![ProgramSignIn::from_rule(
                    AgentProgram::ClaudeCode,
                    &CLAUDE_CODE_SIGN_IN,
                )])
                .expect("one rule shares no name with itself"),
            )
        })
        .clone()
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

/// Runs turns by spawning the Claude Code CLI at `bin`. `Debug` prints the
/// names of the fixed variables, never a value.
#[derive(Clone)]
pub struct ClaudeCodeHarness {
    /// The file to run.
    pub bin: PathBuf,
    /// The version its check read; none when it was not read.
    pub version: Option<semver::Version>,
    /// The sign-in rules of every agent program, for the agent's environment.
    pub rules: Arc<SignInRules>,
    /// The variables its binding fixes, set over the agent's own.
    pub fixed_env: Vec<(String, String)>,
}

impl std::fmt::Debug for ClaudeCodeHarness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeCodeHarness")
            .field("bin", &self.bin)
            .field("version", &self.version)
            .field("rules", &self.rules)
            .field("fixed_env", &names_of(&self.fixed_env))
            .finish()
    }
}

impl ClaudeCodeHarness {
    /// `bin`, no version read, Claude Code's built rule alone, no fixed
    /// variables: for tests that make a harness by hand. The daemon builds
    /// through [`from_run`](Self::from_run) and the manifests' rules.
    pub fn new(bin: PathBuf) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            bin,
            version: None,
            rules: claude_code_rules(),
            fixed_env: Vec::new(),
        }
    }

    /// `bin: run.file`, `version: run.version`, `rules: run.rules`,
    /// `fixed_env: run.fixed_env`.
    pub fn from_run(run: &ProgramRun) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            bin: run.file.clone(),
            version: run.version.clone(),
            rules: Arc::clone(&run.rules),
            fixed_env: run.fixed_env.clone(),
        }
    }
}

impl ClaudeCodeHarness {
    /// For a container: the binding's rules and fixed variables. The file is
    /// the word `claude`, which the engine runs inside the image: no file of
    /// this computer, and no version read.
    pub fn for_binding(binding: &ProgramBinding) -> ClaudeCodeHarness {
        ClaudeCodeHarness {
            bin: PathBuf::from(WORD),
            version: None,
            rules: Arc::clone(&binding.rules),
            fixed_env: binding.fixed_env.clone(),
        }
    }
}

/// The model of a request as the command line may carry it: only one that is
/// a model name ([`is_model_name`]). A stored model can be any text, so one
/// that is not is left out, as if the request had none, and logged by its
/// kind alone, never its value.
fn model_for_line(model: &Option<String>) -> Option<&str> {
    let model = model.as_deref()?;
    if is_model_name(model) {
        return Some(model);
    }
    tracing::warn!("a model that is not a model name was left out of claude's command line");
    None
}

/// `--model` and `--effort`, as the command line has them.
fn model_and_effort(model: &Option<String>, effort: Option<Effort>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(m) = model_for_line(model) {
        args.extend(["--model".to_owned(), m.to_owned()]);
    }
    if let Some(effort) = effort {
        args.extend(["--effort".to_owned(), effort.word().to_owned()]);
    }
    args
}

/// An Ask turn's permissions, in place of the bypass: the three read-only
/// tools alone, every other call denied at once without asking, no MCP
/// server, and none of the user's own settings.
const ASK_LINE: [&str; 9] = [
    "--tools",
    "Read,Grep,Glob",
    "--permission-mode",
    "dontAsk",
    "--permission-prompts",
    "none",
    "--strict-mcp-config",
    "--setting-sources",
    "project,local",
];

/// A Plan turn's permissions, in place of the bypass: the program's own plan
/// mode, nothing asked, no MCP server, and none of the user's own settings.
const PLAN_LINE: [&str; 7] = [
    "--permission-mode",
    "plan",
    "--permission-prompts",
    "none",
    "--strict-mcp-config",
    "--setting-sources",
    "project,local",
];

/// The command line of a turn. `-p` is a flag: the prompt itself is written
/// to claude's stdin, so a prompt starting with `-` is never read as an
/// option and its size is not bounded by the argv limit. Its permissions
/// follow the turn's mode: an Agent turn bypasses them and keeps the user's
/// settings and MCP servers; an Ask turn has [`ASK_LINE`] and a Plan turn
/// [`PLAN_LINE`].
fn build_args(req: &TurnRequest) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let permissions: &[&str] = match req.mode {
        TurnMode::Agent => &["--dangerously-skip-permissions"],
        TurnMode::Plan => &PLAN_LINE,
        TurnMode::Ask => &ASK_LINE,
    };
    args.extend(permissions.iter().map(|s| (*s).to_owned()));
    if let Some(id) = &req.resume_session_id {
        args.extend(["--resume".into(), id.clone()]);
    }
    args.extend(model_and_effort(&req.model, req.effort));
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
const STRUCTURED_OPTIONS: [&str; 12] = [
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
    "--effort",
    "--append-system-prompt",
];

/// How a refusal of an option begins, as a real run of Claude Code 2.1.332
/// printed it for an option it does not know (exit 1, nothing on stdout):
/// `error: unknown option '--<name>'`.
const UNKNOWN_OPTION: &str = "error: unknown option '";

/// The tools a structured run is given: the adapter's read-only ones.
const STRUCTURED_TOOLS: &str = "Read,Grep,Glob";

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
/// lists. Agent turns keep them, and their command line ([`build_args`]).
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
    args.push(STRUCTURED_TOOLS.to_owned());
    args.extend(model_and_effort(&req.model, req.effort));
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
    refused_among(stderr_tail, args, &STRUCTURED_OPTIONS)
}

/// The option of `options` and of `args` that the first refusal line of
/// `stderr_tail` names, as [`refused_option`] reads it.
fn refused_among(
    stderr_tail: &str,
    args: &[String],
    options: &[&'static str],
) -> Option<&'static str> {
    stderr_tail.lines().find_map(|line| {
        let rest = line.strip_prefix(UNKNOWN_OPTION)?;
        let (name, _) = rest.split_once('\'')?;
        if !name.starts_with("--") {
            return None;
        }
        options
            .iter()
            .copied()
            .find(|option| *option == name && args.iter().any(|arg| arg == option))
    })
}

/// What a program that refused `option` as unknown is told. An older program
/// and a newer one that dropped the option print the same line: its
/// `version` tells them apart, and one that was not read is not called
/// older. Neither error holds what the program printed.
fn option_refusal(version: Option<&semver::Version>, option: &'static str) -> HarnessError {
    let minimum = semver::Version::parse(MIN_STRUCTURED_VERSION).expect("a version");
    if version.is_some_and(|version| *version < minimum) {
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
    }
}

/// Every long option a turn's line may hold: the daemon's own names.
const TURN_OPTIONS: [&str; 13] = [
    "--output-format",
    "--verbose",
    "--include-partial-messages",
    "--dangerously-skip-permissions",
    "--permission-mode",
    "--permission-prompts",
    "--tools",
    "--strict-mcp-config",
    "--setting-sources",
    "--resume",
    "--model",
    "--effort",
    "--append-system-prompt",
];

/// As [`refused_option`], against [`TURN_OPTIONS`], read from a failure's
/// message after [`STDERR_TAIL`]: a message with no stderr tail holds
/// nothing the program printed.
fn refused_turn_option(failure: &str, args: &[String]) -> Option<&'static str> {
    let (_, tail) = failure.split_once(STDERR_TAIL)?;
    refused_among(tail, args, &TURN_OPTIONS)
}

/// A turn's `events`, with a failure whose stderr tail holds the program's
/// refusal of one of the turn's own options (`args`, [`refused_turn_option`])
/// said in the daemon's words: an [`HarnessEvent::OptionRefused`], then the
/// failure whose message is [`option_refusal`]'s. Every other event passes as
/// it was. Nothing runs again, in this mode or another.
fn said_by_the_daemon(
    events: BoxStream<'static, HarnessEvent>,
    args: Vec<String>,
    version: Option<semver::Version>,
) -> BoxStream<'static, HarnessEvent> {
    events
        .flat_map(move |event| {
            let refused = match &event {
                HarnessEvent::Failed { message } => refused_turn_option(message, &args),
                _ => None,
            };
            let said = match refused {
                Some(option) => vec![
                    HarnessEvent::OptionRefused,
                    HarnessEvent::Failed {
                        message: option_refusal(version.as_ref(), option).to_string(),
                    },
                ],
                None => vec![event],
            };
            futures::stream::iter(said)
        })
        .boxed()
}

impl ClaudeCodeHarness {
    /// claude with `args` in `cwd`, as the runner starts every program
    /// ([`run::command`]: its stdio piped, killed when dropped, leading a
    /// process group of its own), and given the agent's
    /// environment `env` under the sign-in rules, with the binding's fixed
    /// variables set over it: no plugin secret, and only the sign-in `env`
    /// assigns when it assigns one. The daemon's environment is read once,
    /// here (see [`Self::command_from`]).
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
            &self.rules,
            &self.fixed_env,
        );
        cmd
    }

    /// The engine's command for a `Container` turn: `docker` with
    /// [`turn_args`], in `req.cwd`. Its environment is the engine's from
    /// `snapshot` plus the program's variables ([`container_env`]); the
    /// arguments name those and never hold a value.
    ///
    /// The floor beneath the service's own refusal: a variable that is one
    /// the engine's command is given (`HOME`, `PATH`, `DOCKER_HOST`, ...) is
    /// refused here, since its value would replace the engine's own.
    fn container_command_from(
        &self,
        req: &TurnRequest,
        place: &ContainerRun,
        snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Result<Command, HarnessError> {
        let env = container_env(
            &req.env,
            AgentProgram::ClaudeCode,
            &self.rules,
            &self.fixed_env,
        );
        if let Some(name) = colliding_name(&env) {
            return Err(HarnessError::Failed(format!(
                "the container's environment may not set {name}: the container engine's command needs it"
            )));
        }
        debug_assert!(
            env.names().iter().all(|name| !name.contains('=')),
            "a variable's name holds `=`, which `-e NAME` cannot carry"
        );
        let args = turn_args(
            &place.labels,
            place.limits,
            &place.image,
            env.names(),
            WORD,
            &build_args(req),
        );
        let snapshot: Vec<_> = snapshot.into_iter().collect();
        let mut cmd = run::command(&place.file, args, &req.cwd);
        set_engine_env_with(&mut cmd, &snapshot, env.values());
        Ok(cmd)
    }

    /// The process of a `Sandboxed` turn: what the adapter builds around
    /// this program's arguments, with this harness's file given as the
    /// program's own, and its environment exactly the adapter's (the
    /// daemon's reaches it not at all). Also the folder it runs in.
    fn sandboxed_command(&self, req: &TurnRequest, place: &SandboxRun) -> (Command, PathBuf) {
        let spawn = place
            .adapter
            .turn_command(place, &self.bin, build_args(req));
        let mut cmd = run::command(&spawn.file, spawn.args, &spawn.cwd);
        set_sandbox_env(&mut cmd, &spawn.env);
        (cmd, spawn.cwd)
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
        // The program's own arguments, wherever it runs: an option it refuses
        // is read against them, in each of the three places.
        let args = build_args(&req);
        let version = self.version.clone();
        if let TurnPlace::Container(place) = &req.place {
            let cmd = self.container_command_from(&req, place, std::env::vars_os())?;
            let name = ContainerNames::of(place.labels.agent).turn;
            // After the daemon's start sweep (it would remove this container),
            // and after the removal of a container of this name given up a
            // moment ago (the engine refuses a name still in use).
            place.in_flight.before_start(&name).await;
            let child = run::spawn(cmd, &req.cwd, WORD).await?;
            // After the spawn: a start that failed made no container.
            let guard = ContainerGuard::arm(&place.in_flight, &place.file, &name);
            let events = run::turn_events_with(
                child,
                req.prompt,
                ClaudeLines,
                WORD,
                container::exit_sentence,
            );
            return Ok(guarded(said_by_the_daemon(events, args, version), guard));
        }
        if let TurnPlace::Sandboxed(place) = &req.place {
            let (cmd, cwd) = self.sandboxed_command(&req, place);
            let child = run::spawn(cmd, &cwd, WORD).await?;
            let shape = RunShape {
                explain: place.adapter.exit_sentence(),
                stop_grace: place.adapter.stop().grace,
                stderr: Some(place.adapter.stderr_sorter(place)),
            };
            let events = run::turn_events_shaped(child, req.prompt, ClaudeLines, WORD, shape);
            return Ok(said_by_the_daemon(events, args, version));
        }
        let child = self.spawn(args.clone(), &req.cwd, &req.env).await?;
        let events = run::turn_events(child, req.prompt, ClaudeLines, WORD);
        Ok(said_by_the_daemon(events, args, version))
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
        if let Err(HarnessError::Failed(_) | HarnessError::Refused(_)) = &result {
            return result;
        }
        // Non-zero exit and nothing usable on stdout.
        let tail = ended.tail().await;
        if let Some(option) = refused_option(&tail, &args) {
            // It refused the command line before the run started.
            return Err(option_refusal(self.version.as_ref(), option));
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
    use std::time::Duration;

    use smithagents_core::agent::TurnMode;

    use super::*;

    fn structured(model: Option<&str>) -> StructuredRequest {
        StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            schema: serde_json::json!({"type": "object"}),
            model: model.map(str::to_owned),
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        }
    }

    fn turn(resume: Option<&str>, model: Option<&str>, append: Option<&str>) -> TurnRequest {
        TurnRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("."),
            resume_session_id: resume.map(str::to_owned),
            model: model.map(str::to_owned),
            effort: None,
            system_prompt_append: append.map(str::to_owned),
            env: AgentEnv::default(),
            place: TurnPlace::Host,
            mode: TurnMode::Agent,
        }
    }

    /// A structured request as the polish passes make it.
    fn polish_like(model: Option<&str>, append: Option<&str>) -> StructuredRequest {
        let mut req = structured(model);
        req.system_prompt_append = append.map(str::to_owned);
        req
    }

    #[test]
    fn an_effort_follows_the_model_and_is_none_by_default() {
        let mut t = turn(None, Some("opus"), None);
        t.effort = Some(Effort::High);
        assert_eq!(build_args(&t)[6..], ["--model", "opus", "--effort", "high"]);
        let mut s = polish_like(Some("haiku"), None);
        s.effort = Some(Effort::Xhigh);
        let args = build_structured_args(&s);
        assert_eq!(
            args[args.len() - 4..],
            ["--model", "haiku", "--effort", "xhigh"]
        );
        assert!(STRUCTURED_OPTIONS.contains(&"--effort"));
    }

    #[test]
    fn a_model_that_is_not_a_model_name_reaches_no_command_line() {
        for stored in ["-p rm", "opus plan", "--dangerously", "", "a\nb"] {
            let mut t = turn(Some("s-1"), Some(stored), Some("be brief"));
            t.effort = Some(Effort::Low);
            assert_eq!(
                build_args(&t)[6..],
                [
                    "--resume",
                    "s-1",
                    "--effort",
                    "low",
                    "--append-system-prompt",
                    "be brief"
                ],
                "a turn"
            );
            let mut s = polish_like(Some(stored), Some("terse"));
            s.effort = Some(Effort::Low);
            let args = build_structured_args(&s);
            assert_eq!(
                args[args.len() - 4..],
                ["--effort", "low", "--append-system-prompt", "terse"],
                "a structured run"
            );
            assert!(!args.iter().any(|a| a == "--model"));
        }
        // A real model name still goes through.
        assert!(build_args(&turn(None, Some("claude-opus-4-1[1m]"), None))
            .contains(&"claude-opus-4-1[1m]".to_owned()));
    }

    #[test]
    fn a_harness_made_from_a_run_is_given_its_file_version_rules_and_fixed_variables() {
        let rules = Arc::new(
            SignInRules::new(vec![ProgramSignIn::from_rule(
                AgentProgram::ClaudeCode,
                &CLAUDE_CODE_SIGN_IN,
            )])
            .unwrap(),
        );
        let run = ProgramRun {
            program: AgentProgram::ClaudeCode,
            file: PathBuf::from("/path/to/claude"),
            version: Some(semver::Version::new(2, 1, 332)),
            fixed_env: vec![("A1_FIXED".into(), "on".into())],
            default_model: None,
            rules: Arc::clone(&rules),
        };
        let made = ClaudeCodeHarness::from_run(&run);
        assert_eq!(
            (made.bin, made.version, made.fixed_env),
            (run.file, run.version, run.fixed_env)
        );
        assert!(Arc::ptr_eq(&made.rules, &rules));
        let plain = ClaudeCodeHarness::new(PathBuf::from("/path/to/claude"));
        assert_eq!((plain.version, plain.fixed_env), (None, vec![]));
        assert!(
            plain.rules.rule(AgentProgram::ClaudeCode).is_some()
                && plain.rules.rule(AgentProgram::Codex).is_none()
        );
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

    /// `turn(resume, model, None)` in `mode`.
    fn turn_in(mode: TurnMode, resume: Option<&str>, model: Option<&str>) -> TurnRequest {
        TurnRequest {
            mode,
            ..turn(resume, model, None)
        }
    }

    #[test]
    fn each_mode_s_command_line_is_what_it_was() {
        let start = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ];
        let plan = [
            "--permission-mode",
            "plan",
            "--permission-prompts",
            "none",
            "--strict-mcp-config",
            "--setting-sources",
            "project,local",
        ];
        let ask = [
            "--tools",
            "Read,Grep,Glob",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--strict-mcp-config",
            "--setting-sources",
            "project,local",
        ];
        let end = ["--resume", "s-1", "--model", "opus", "--effort", "high"];
        for (mode, line) in [(TurnMode::Plan, &plan[..]), (TurnMode::Ask, &ask[..])] {
            let plain: Vec<&str> = start.iter().chain(line).copied().collect();
            assert_eq!(build_args(&turn_in(mode, None, None)), plain, "{mode:?}");
            let mut req = turn_in(mode, Some("s-1"), Some("opus"));
            req.effort = Some(Effort::High);
            let full: Vec<&str> = plain.iter().chain(&end).copied().collect();
            let args = build_args(&req);
            assert_eq!(args, full, "{mode:?}");
            assert!(
                !args
                    .iter()
                    .any(|arg| arg == "--dangerously-skip-permissions"),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn only_a_turn_s_own_option_refused_as_unknown_is_read() {
        let ask = build_args(&turn_in(TurnMode::Ask, None, None));
        let agent = build_args(&turn(None, None, None));
        let refused = "claude exited with exit status: 1; stderr: error: unknown option '--tools'";
        assert_eq!(refused_turn_option(refused, &ask), Some("--tools"));
        // Agent's line holds no `--tools`.
        assert_eq!(refused_turn_option(refused, &agent), None);
        // Not an option of any turn's line.
        let other =
            "claude exited with exit status: 1; stderr: error: unknown option '--frobnicate'";
        assert_eq!(refused_turn_option(other, &ask), None);
        // No stderr tail in the message: nothing the program printed.
        assert_eq!(
            refused_turn_option("error: unknown option '--tools'", &ask),
            None
        );
        // Every option a turn's line can hold, in each mode, is one the match
        // knows.
        for mode in TurnMode::ALL {
            let mut req = turn_in(mode, Some("s-1"), Some("opus"));
            req.effort = Some(Effort::Max);
            req.system_prompt_append = Some("be brief".into());
            for arg in build_args(&req) {
                if arg.starts_with("--") {
                    assert!(TURN_OPTIONS.contains(&arg.as_str()), "{mode:?}: {arg}");
                }
            }
        }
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
    fn claude_is_given_the_agent_s_environment() {
        use std::ffi::OsStr;

        use smithagents_plugin_host::Secret;

        // The real path, through `std::env::vars_os()`. It changes nothing
        // and looks only at the names it chose: `PATH`, which cargo runs
        // every test with, and its own. What the builder drops is proved
        // below with a snapshot of the test's own.
        let harness = ClaudeCodeHarness::new(PathBuf::from("claude"));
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
        let harness = ClaudeCodeHarness::new(PathBuf::from("claude"));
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

    fn claude_rules() -> SignInRules {
        SignInRules::new(vec![ProgramSignIn::from_rule(
            AgentProgram::ClaudeCode,
            &CLAUDE_CODE_SIGN_IN,
        )])
        .unwrap()
    }

    fn container_run() -> crate::harness::ContainerRun {
        crate::harness::ContainerRun {
            file: PathBuf::from("/path/to/docker"),
            image: "smithagents-agent:1".into(),
            labels: crate::engine::container::Labels {
                home: "0123456789abcdef".into(),
                agent: "1a2b3c4d-5e6f-4a8b-9c0d-112233445566".parse().unwrap(),
            },
            limits: crate::engine::container::Limits {
                memory_mb: 4096,
                cpus: 2.0,
            },
            in_flight: crate::engine::container::InFlight::default(),
        }
    }

    fn given(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|&(k, v)| (k.to_owned(), smithagents_plugin_host::Secret::new(v)))
                .collect(),
        )
    }

    fn os(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|&(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    /// The command's own variables, sorted: what the process is given.
    fn explicit_env(cmd: &Command) -> Vec<(String, String)> {
        let mut vars: Vec<_> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
            })
            .collect();
        vars.sort();
        vars
    }

    #[test]
    fn a_container_turn_s_command_is_the_engine_s_with_names_only() {
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: Vec::new(),
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let req = TurnRequest {
            env: given(&[("CLAUDE_CODE_OAUTH_TOKEN", "sa-given-5d2a")]),
            place: TurnPlace::Container(container_run()),
            ..turn(None, None, None)
        };
        let snapshot = [
            ("PATH", "/usr/bin"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"),
            ("DOCKER_PASSWORD", "leak-1"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "host-token"),
        ];
        let run = container_run();
        let cmd = harness
            .container_command_from(&req, &run, os(&snapshot))
            .unwrap();
        assert_eq!(cmd.as_std().get_program(), "/path/to/docker");
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            turn_args(
                &run.labels,
                run.limits,
                &run.image,
                &[
                    "CLAUDE_CODE_OAUTH_TOKEN".into(),
                    "MISE_NOT_FOUND_AUTO_INSTALL".into()
                ],
                "claude",
                &build_args(&req)
            )
        );
        assert!(args
            .iter()
            .all(|a| !a.contains("sa-given-5d2a") && !a.contains("host-token")));
        let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect()
        };
        assert_eq!(
            explicit_env(&cmd),
            pairs(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "sa-given-5d2a"),
                ("DOCKER_HOST", "unix:///path/to/docker.sock"),
                ("MISE_NOT_FOUND_AUTO_INSTALL", "false"),
                ("PATH", "/usr/bin")
            ])
        );
        assert_eq!(cmd.as_std().get_current_dir(), Some(Path::new(".")));
    }

    #[test]
    fn a_container_turn_carries_the_mode_s_line() {
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: Vec::new(),
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let req = TurnRequest {
            place: TurnPlace::Container(container_run()),
            ..turn_in(TurnMode::Plan, None, None)
        };
        let cmd = harness
            .container_command_from(&req, &container_run(), os(&[("PATH", "/usr/bin")]))
            .unwrap();
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--permission-mode", "plan"]),
            "{args:?}"
        );
        assert!(
            !args.iter().any(|a| a == "--dangerously-skip-permissions"),
            "{args:?}"
        );
    }

    #[test]
    fn a_container_never_overrides_the_engine_s_own_variables() {
        for name in ["HOME", "DOCKER_HOST", "PATH"] {
            let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
                program: AgentProgram::ClaudeCode,
                fixed_env: vec![(name.to_owned(), "fixed-5ecret-value".to_owned())],
                default_model: None,
                rules: Arc::new(claude_rules()),
            });
            let req = TurnRequest {
                place: TurnPlace::Container(container_run()),
                ..turn(None, None, None)
            };
            let refused = harness
                .container_command_from(&req, &container_run(), os(&[("PATH", "/usr/bin")]))
                .unwrap_err();
            assert!(matches!(refused, HarnessError::Failed(_)), "{name}");
            assert!(!refused.to_string().contains("fixed-5ecret-value"));
        }
        // A given variable of the same kind is refused alike.
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: Vec::new(),
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let req = TurnRequest {
            env: given(&[("DOCKER_HOST", "tcp://other.invalid:2375")]),
            place: TurnPlace::Container(container_run()),
            ..turn(None, None, None)
        };
        let refused = harness
            .container_command_from(&req, &container_run(), os(&[]))
            .unwrap_err();
        assert!(!refused.to_string().contains("other.invalid"));
    }

    #[test]
    fn a_harness_prints_the_names_of_its_fixed_variables_and_never_a_value() {
        let harness = ClaudeCodeHarness::for_binding(&ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: vec![("SA_FIXED_NAME".to_owned(), "fixed-5ecret-value".to_owned())],
            default_model: None,
            rules: Arc::new(claude_rules()),
        });
        let text = format!("{harness:?}");
        assert!(text.contains("SA_FIXED_NAME"), "{text}");
        assert!(!text.contains("fixed-5ecret-value"), "{text}");
    }

    #[test]
    fn a_container_run_prints_the_agent_and_the_limits_only() {
        let text = format!("{:?}", TurnPlace::Container(container_run()));
        assert!(text.contains("1a2b3c4d") && text.contains("4096"), "{text}");
        assert!(
            !text.contains("/path/to/docker") && !text.contains("smithagents-agent"),
            "{text}"
        );
    }
}
