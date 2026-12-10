//! A Strands Box profile per agent: the folder rule, the program file box is
//! given, `box profile create` and `box profile delete`.
//!
//! A profile is made with every import of the person's Claude Code set-up
//! off, in the daemon's own box home. Nothing here holds a value: the
//! arguments name tools, a policy and a file, and box's stderr (which names
//! host paths) is said with the home folder as `~` and never logged.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use semver::Version;
use smithagents_core::agent::Isolation;
use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::BoxPolicy;
use tokio::io::AsyncReadExt;

use super::check::private_folders;
use super::env::{BoxConfig, BoxEnv};
use super::runner::{call_box, BoxCall, BoxCallError, BoxOutput, BOX_CALL_FOR};
use crate::sandbox::record::home_as_tilde;
use crate::sandbox::{SandboxCode, SandboxRefusal, SandboxedAgent};

/// Said when the agent's folder is one box would refuse.
pub const FOLDER_REFUSED: &str = "Strands Box cannot guard a folder under /tmp or the home folder itself. Move the repository, or choose no sandbox.";

/// Every import of the person's Claude Code set-up, off (box 0.3.3 accepts
/// all seven).
pub const CREATE_IMPORTS_OFF: [&str; 7] = [
    "claude.import-skills=false",
    "claude.import-settings=false",
    "claude.import-app-state=false",
    "claude.import-memory=false",
    "claude.import-env=false",
    "claude.import-mcp=false",
    "claude.import-hooks=false",
];

/// The most of box's stdout a profile call keeps: it says one line.
const PROFILE_OUT_MAX: usize = 64 * 1024;

/// The most characters of box's own line in a setup sentence.
const SETUP_LINE_MAX: usize = 200;

/// The id's first 12 hex digits.
#[must_use]
pub fn id12(id: AgentId) -> String {
    id.0.simple().to_string().chars().take(12).collect()
}

/// The agent's profile: `sa-` and [`id12`].
#[must_use]
pub fn profile_name(id: AgentId) -> String {
    format!("sa-{}", id12(id))
}

/// Whether `name` is shaped as [`profile_name`] makes it: `sa-` and 12 of
/// `0-9a-f`.
#[must_use]
pub fn is_profile_name(name: &str) -> bool {
    name.strip_prefix("sa-").is_some_and(|rest| {
        rest.len() == 12 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether box would refuse `folder` (or, for a worktree, `repository`):
/// under `/tmp` or `/private/tmp`, or the person's home itself. Paths are
/// given canonical.
#[must_use]
pub fn folder_refused(folder: &Path, repository: Option<&Path>, user_home: Option<&Path>) -> bool {
    let refused = |path: &Path| {
        path.starts_with("/tmp")
            || path.starts_with("/private/tmp")
            || user_home.is_some_and(|home| path == home)
    };
    refused(folder) || repository.is_some_and(refused)
}

/// The file box is given: a mise shim's install of `version` when there is
/// one (the shim's folder is named `shims`, and
/// `<that folder>/../installs/claude/<version>/claude` exists), else `found`
/// as it is.
#[must_use]
pub fn claude_path(
    found: &Path,
    version: Option<&Version>,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    let install = version.and_then(|version| {
        let shims = found.parent()?;
        if shims.file_name()? != "shims" {
            return None;
        }
        let install = shims
            .parent()?
            .join("installs/claude")
            .join(version.to_string())
            .join("claude");
        exists(&install).then_some(install)
    });
    install.unwrap_or_else(|| found.to_path_buf())
}

/// Whether `head` (a file's first bytes) begins a Mach-O, a universal or an
/// ELF program.
#[must_use]
pub fn is_native_program(head: &[u8]) -> bool {
    const MAGICS: [[u8; 4]; 7] = [
        *b"\x7fELF",
        [0xfe, 0xed, 0xfa, 0xce],
        [0xfe, 0xed, 0xfa, 0xcf],
        [0xce, 0xfa, 0xed, 0xfe],
        [0xcf, 0xfa, 0xed, 0xfe],
        [0xca, 0xfe, 0xba, 0xbe],
        [0xbe, 0xba, 0xfe, 0xca],
    ];
    head.get(..4)
        .is_some_and(|first| MAGICS.iter().any(|magic| magic == first))
}

/// `anthropic` when `sign_in` holds `ANTHROPIC_API_KEY`, else
/// `claude-subscription`.
#[must_use]
pub fn model_pack(sign_in: &[String]) -> &'static str {
    if sign_in.iter().any(|name| name == "ANTHROPIC_API_KEY") {
        "anthropic"
    } else {
        "claude-subscription"
    }
}

/// The arguments of `box profile create` for `name`.
#[must_use]
pub fn create_args(
    name: &str,
    pack: &str,
    policy: BoxPolicy,
    tools: &[String],
    claude: &Path,
) -> Vec<String> {
    let policy = match policy {
        BoxPolicy::Open => "open",
        BoxPolicy::Scoped => "scoped",
        BoxPolicy::Locked => "locked",
    };
    let mut args: Vec<String> = [
        "profile".to_owned(),
        "create".to_owned(),
        name.to_owned(),
        "--with".to_owned(),
        format!("claude,{pack}"),
        "--policy".to_owned(),
        policy.to_owned(),
        "--tools".to_owned(),
        tools.join(","),
    ]
    .into();
    let options = [
        "claude.host=anthropic".to_owned(),
        "agent.skip-permissions=true".to_owned(),
        format!("claude.path={}", claude.to_string_lossy()),
    ];
    for option in options.iter().map(String::as_str).chain(CREATE_IMPORTS_OFF) {
        args.push("--option".to_owned());
        args.push(option.to_owned());
    }
    args
}

/// The arguments of `box profile delete` for `name`.
#[must_use]
pub fn delete_args(name: &str) -> Vec<String> {
    ["profile", "delete", name, "--no-ask"]
        .map(str::to_owned)
        .into()
}

/// `text` with the person's home written `~`.
fn tilde(text: &str, user_home: Option<&Path>) -> String {
    match user_home.and_then(Path::to_str) {
        Some(home) if !home.is_empty() && home != "/" => home_as_tilde(text, home),
        _ => text.to_owned(),
    }
}

/// What a box line says, without `box: ` / `strands-box: ` and a following
/// `error: `, the home as `~`, cut to `max` characters, with no `.` at its
/// end.
#[must_use]
pub fn box_line_text(line: &str, user_home: Option<&Path>, max: usize) -> String {
    let line = line.trim();
    let line = ["box:", "strands-box:"]
        .iter()
        .find_map(|prefix| line.strip_prefix(prefix))
        .map_or(line, str::trim_start);
    let line = line.strip_prefix("error: ").unwrap_or(line);
    let said = tilde(line, user_home);
    let cut: String = said.chars().take(max).collect();
    cut.trim_end().trim_end_matches('.').to_owned()
}

/// Whether `line` is box's own error line.
fn is_error_line(line: &str) -> bool {
    ["box: ", "strands-box: "]
        .iter()
        .find_map(|prefix| line.strip_prefix(prefix))
        .is_some_and(|rest| rest.starts_with("error"))
}

/// `Strands Box could not set up this agent: <what>.`
pub(super) fn could_not_set_up(what: &str) -> SandboxRefusal {
    SandboxRefusal {
        code: SandboxCode::SetupFailed,
        sentence: format!("Strands Box could not set up this agent: {what}."),
    }
}

/// `Strands Box could not set up this agent: LINE.` from box's stderr: its
/// first error line, else its last line, else `box exited with <code>`;
/// LINE at most 200 characters.
#[must_use]
pub fn setup_failed(stderr: &str, code: Option<i32>, user_home: Option<&Path>) -> SandboxRefusal {
    // Only the end is trimmed: an indented line belongs to a note above it
    // and is never the error line.
    let all: Vec<&str> = stderr
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim_start().is_empty())
        .collect();
    let chosen = all
        .iter()
        .copied()
        .find(|line| is_error_line(line))
        .or_else(|| all.last().copied());
    let text = chosen
        .map(|line| box_line_text(line, user_home, SETUP_LINE_MAX))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| match code {
            Some(code) => format!("box exited with {code}"),
            None => "box was ended".to_owned(),
        });
    could_not_set_up(&text)
}

/// A call of box that gave no answer, as a refusal.
fn unanswered(error: BoxCallError) -> SandboxRefusal {
    match error {
        BoxCallError::TimedOut => could_not_set_up("box did not answer in time"),
        BoxCallError::Spawn(_) | BoxCallError::TooLarge => {
            could_not_set_up("box could not be started")
        }
    }
}

/// Runs one profile call of box and gives its answer when box exited 0, else
/// the refusal that says why.
async fn profile_call(
    file: &Path,
    call: BoxCall,
    user_home: Option<&Path>,
) -> Result<BoxOutput, SandboxRefusal> {
    let answer = call_box(file, call).await.map_err(unanswered)?;
    if answer.code == Some(0) {
        Ok(answer)
    } else {
        Err(setup_failed(&answer.stderr, answer.code, user_home))
    }
}

/// The refusal for a program box cannot run: `file` is said with the home as
/// `~`.
fn program_unusable(file: &str, user_home: Option<&Path>) -> SandboxRefusal {
    SandboxRefusal {
        code: SandboxCode::ProgramUnusable,
        sentence: format!(
            "Strands Box cannot run this runtime's claude ({}): it needs Claude Code's native program, not a script.",
            tilde(file, user_home)
        ),
    }
}

/// Whether the file's first bytes begin a native program; a file that cannot
/// be read does not.
async fn is_native_file(file: &Path) -> bool {
    let Ok(mut opened) = tokio::fs::File::open(file).await else {
        return false;
    };
    let mut head = [0_u8; 4];
    opened.read_exact(&mut head).await.is_ok() && is_native_program(&head)
}

/// The folder and (for a worktree) the repository, canonical, against the
/// folder rule.
async fn check_folder(
    agent: &SandboxedAgent,
    user_home: Option<&Path>,
) -> Result<(), SandboxRefusal> {
    let unreadable = || could_not_set_up("its folder could not be read");
    let folder = tokio::fs::canonicalize(&agent.folder)
        .await
        .map_err(|_| unreadable())?;
    let repository = if agent.isolation == Isolation::Worktree {
        Some(
            tokio::fs::canonicalize(&agent.repository)
                .await
                .map_err(|_| unreadable())?,
        )
    } else {
        None
    };
    // The person's home as the folders are: through every link.
    let home = match user_home {
        Some(home) => Some(
            tokio::fs::canonicalize(home)
                .await
                .unwrap_or_else(|_| home.to_path_buf()),
        ),
        None => None,
    };
    if folder_refused(&folder, repository.as_deref(), home.as_deref()) {
        return Err(SandboxRefusal {
            code: SandboxCode::FolderRefused,
            sentence: FOLDER_REFUSED.to_owned(),
        });
    }
    Ok(())
}

/// The folder rule, the program, then `box profile create` in the agent's
/// folder. A create that fails or times out after box wrote the agent's
/// profile deletes it, when the profile was not there before the call.
///
/// # Errors
/// `sandbox_folder_refused`, `sandbox_program_unusable` or
/// `sandbox_setup_failed`.
pub async fn create_profile(
    file: &Path,
    env: &BoxEnv,
    config: &BoxConfig,
    agent: &SandboxedAgent,
) -> Result<(), SandboxRefusal> {
    let user_home = config.user_home.as_deref();
    check_folder(agent, user_home).await?;
    let Some(made) = agent.made_with.as_ref() else {
        return Err(program_unusable("claude", user_home));
    };
    // A program file of this computer is what Strands Box runs.
    let Some(program_file) = made.program_file.as_deref() else {
        return Err(program_unusable("claude", user_home));
    };
    let claude = claude_path(program_file, made.program_version.as_ref(), Path::exists);
    if !is_native_file(&claude).await {
        return Err(program_unusable(&claude.to_string_lossy(), user_home));
    }
    private_folders(config)
        .await
        .map_err(|_| could_not_set_up("box could not be started"))?;
    let args = create_args(
        &profile_name(agent.id),
        model_pack(&made.sign_in),
        agent.sandbox.policy.unwrap_or_default(),
        &made.tools,
        &claude,
    );
    let given = agent
        .fixed_env
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let call = BoxCall {
        args,
        cwd: agent.folder.clone(),
        env: env.with(given),
        timeout: BOX_CALL_FOR,
        max_out: PROFILE_OUT_MAX,
    };
    let folder = config
        .box_home()
        .join("profiles")
        .join(profile_name(agent.id));
    // A folder that cannot be read is taken for one that was there.
    let was_there = tokio::fs::try_exists(&folder).await.unwrap_or(true);
    let Err(refusal) = profile_call(file, call, user_home).await else {
        return Ok(());
    };
    // Box may have written the profile before it failed or timed out; one
    // this call made is taken away, one that was there is not touched.
    if !was_there && tokio::fs::try_exists(&folder).await.unwrap_or(false) {
        let name = profile_name(agent.id);
        if delete_profile(file, env, config, &name).await.is_err() {
            tracing::warn!(
                agent_id = %agent.id,
                "a Strands Box profile was not deleted; left to the sweep"
            );
        }
    }
    Err(refusal)
}

/// `box profile delete <name> --no-ask` (by name: the sweep deletes profiles
/// that have no agent). Its refusal's sentence is never shown: a close reads
/// only that it failed, and callers log its code only. A name not shaped as
/// [`profile_name`] makes it (one read from box's own list may begin with
/// `-`) is refused before box runs.
///
/// # Errors
/// `sandbox_setup_failed` (its code is what callers read) when `name` is not
/// a profile's name, or box refuses or does not answer.
pub async fn delete_profile(
    file: &Path,
    env: &BoxEnv,
    config: &BoxConfig,
    name: &str,
) -> Result<(), SandboxRefusal> {
    if !is_profile_name(name) {
        return Err(could_not_set_up("box could not be started"));
    }
    private_folders(config)
        .await
        .map_err(|_| could_not_set_up("box could not be started"))?;
    let call = BoxCall {
        args: delete_args(name),
        cwd: config.box_home(),
        env: env.with([]),
        timeout: BOX_CALL_FOR,
        max_out: PROFILE_OUT_MAX,
    };
    profile_call(file, call, config.user_home.as_deref())
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use semver::Version;
    use smithagents_core::sandbox::BoxPolicy;

    use super::*;

    #[test]
    fn the_folder_rule_refuses_tmp_and_the_home_folder_itself() {
        let home = Some(Path::new("/path/to/person"));
        assert!(folder_refused(Path::new("/tmp/work"), None, home));
        assert!(folder_refused(Path::new("/private/tmp/work"), None, home));
        assert!(folder_refused(Path::new("/path/to/person"), None, home));
        assert!(folder_refused(
            Path::new("/path/to/work/wt"),
            Some(Path::new("/private/tmp/repo")),
            home
        ));
        assert!(!folder_refused(
            Path::new("/path/to/person/code/work"),
            None,
            home
        ));
        assert!(!folder_refused(
            Path::new("/private/var/tmp/work"),
            None,
            home
        ));
        assert!(!folder_refused(Path::new("/tmpfiles/work"), None, home));
    }

    #[test]
    fn a_shim_is_followed_to_its_install_and_a_script_is_not_native() {
        let shim = Path::new("/path/to/mise/data/shims/claude");
        let v = Version::new(2, 1, 339);
        let install = PathBuf::from("/path/to/mise/data/installs/claude/2.1.339/claude");
        assert_eq!(claude_path(shim, Some(&v), |p| p == install), install);
        assert_eq!(claude_path(shim, Some(&v), |_| false), shim);
        assert_eq!(claude_path(shim, None, |_| true), shim);
        assert_eq!(
            claude_path(Path::new("/path/to/bin/claude"), Some(&v), |_| true),
            PathBuf::from("/path/to/bin/claude")
        );
        assert!(is_native_program(b"\x7fELF\x02\x01"));
        assert!(is_native_program(&[0xcf, 0xfa, 0xed, 0xfe]));
        assert!(is_native_program(&[0xca, 0xfe, 0xba, 0xbe]));
        assert!(!is_native_program(b"#!/bin/sh"));
        assert!(!is_native_program(b""));
    }

    #[test]
    fn the_create_and_delete_arguments() {
        let tools = vec!["git".to_owned(), "npm".to_owned()];
        let args = create_args(
            "sa-0123456789ab",
            "anthropic",
            BoxPolicy::Scoped,
            &tools,
            Path::new("/path/to/claude"),
        );
        let want = [
            "profile",
            "create",
            "sa-0123456789ab",
            "--with",
            "claude,anthropic",
            "--policy",
            "scoped",
            "--tools",
            "git,npm",
            "--option",
            "claude.host=anthropic",
            "--option",
            "agent.skip-permissions=true",
            "--option",
            "claude.path=/path/to/claude",
            "--option",
            "claude.import-skills=false",
            "--option",
            "claude.import-settings=false",
            "--option",
            "claude.import-app-state=false",
            "--option",
            "claude.import-memory=false",
            "--option",
            "claude.import-env=false",
            "--option",
            "claude.import-mcp=false",
            "--option",
            "claude.import-hooks=false",
        ];
        assert_eq!(args, want);
        assert_eq!(
            delete_args("sa-0123456789ab"),
            ["profile", "delete", "sa-0123456789ab", "--no-ask"]
        );
        assert_eq!(
            model_pack(&["CLAUDE_CODE_OAUTH_TOKEN".into()]),
            "claude-subscription"
        );
        assert_eq!(model_pack(&["ANTHROPIC_API_KEY".into()]), "anthropic");
    }

    #[test]
    fn a_box_line_is_said_without_its_prefix_with_the_home_as_tilde() {
        let home = Some(Path::new("/path/to/person"));
        assert_eq!(
            box_line_text(
                "box: error: could not start /path/to/person/bin/claude.",
                home,
                200
            ),
            "could not start ~/bin/claude"
        );
        assert_eq!(
            box_line_text(
                "strands-box: error[B0119]: containment setup failed",
                home,
                200
            ),
            "error[B0119]: containment setup failed"
        );
        assert_eq!(
            box_line_text(&format!("box: error: {}", "x".repeat(400)), home, 200)
                .chars()
                .count(),
            200
        );
    }

    #[test]
    fn the_setup_sentence_is_box_s_first_error_line_else_its_last() {
        let home = Some(Path::new("/path/to/person"));
        let said = |stderr: &str, code| setup_failed(stderr, code, home).sentence;
        assert_eq!(
            said(
                "box: note: a thing\nbox: error: no room in /path/to/person/x\nbox: error: later\n",
                Some(1)
            ),
            "Strands Box could not set up this agent: no room in ~/x."
        );
        assert_eq!(
            said("one\nthe last line\n\n", Some(1)),
            "Strands Box could not set up this agent: the last line."
        );
        assert_eq!(
            said("", Some(3)),
            "Strands Box could not set up this agent: box exited with 3."
        );
        assert_eq!(
            setup_failed("", None, home).code,
            crate::sandbox::SandboxCode::SetupFailed
        );
    }

    #[test]
    fn an_indented_line_is_never_the_error_line() {
        let home = Some(Path::new("/path/to/person"));
        let stderr =
            "box: note: a thing\n  box: error: an indented note\nbox: error: the real one\n";
        assert_eq!(
            setup_failed(stderr, Some(1), home).sentence,
            "Strands Box could not set up this agent: the real one."
        );
    }

    #[test]
    fn a_line_loses_box_s_prefix_with_any_white_space_after_it() {
        for line in [
            "box: error: x",
            "box:  error: x",
            "box:\terror: x",
            "strands-box:   error: x",
        ] {
            assert_eq!(box_line_text(line, None, 300), "x", "{line:?}");
        }
    }

    #[test]
    fn only_a_profile_name_the_daemon_makes_is_one() {
        assert!(is_profile_name("sa-0123456789ab"));
        assert!(is_profile_name(&profile_name(AgentId::new())));
        for not in [
            "-sa-0123456789ab",
            "sa-0123456789AB",
            "sa-0123456789a",
            "sa-0123456789abc",
            "x-0123456789ab",
            "--help",
            "",
        ] {
            assert!(!is_profile_name(not), "{not:?} was taken for a profile");
        }
    }
}
