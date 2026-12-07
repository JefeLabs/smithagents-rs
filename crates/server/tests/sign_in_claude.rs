//! Claude Code's sign-in check, run against the tree's `fake-claude` only:
//! no real `claude` runs here. The stand-in lives in a folder of the test's
//! own temporary directory.
#![cfg(unix)]

use std::ffi::OsString;
use std::fmt::Display;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::{ProgramSignIn, SignInRule, SignInRules, CLAUDE_CODE_SIGN_IN};
use smithagents_core::sign_ins::SignInState;
use smithagents_plugin_host::Secret;
use smithagents_server::secrets::AgentEnv;
use smithagents_server::sign_ins::claude::{
    in_effect, outcome, parse_status, run_auth_status_from, AuthMethod, StatusRun, CHECK_TIMEOUT,
};
use tempfile::TempDir;

/// A helper's failure is a panic with its own words.
fn ok<T, E: Display>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn sh_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

fn text(path: &Path) -> String {
    path.to_str()
        .unwrap_or_else(|| panic!("{path:?} is not UTF-8"))
        .to_owned()
}

fn private_folder(path: &Path) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

/// A `bin` and a `records` folder in a temporary directory, `bin/claude` a
/// wrapper around fake-claude, and a home to run in.
struct Fx {
    _dir: TempDir,
    claude: PathBuf,
    records: PathBuf,
    home: PathBuf,
    rules: SignInRules,
}

fn codex_rule() -> SignInRule {
    SignInRule {
        variables: &["CODEX_API_KEY"],
        folder: None,
    }
}

impl Fx {
    fn build(extra: &[(&str, &str)]) -> Result<Fx, Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let (bin, records, home) = (
            dir.path().join("bin"),
            dir.path().join("records"),
            dir.path().join("home"),
        );
        for folder in [&bin, &records, &home] {
            private_folder(folder)?;
        }
        let home = home.canonicalize()?;
        let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");
        // The stand-in is a guarded script, warmed by the shared helper: its
        // first run is slow on macOS, and a check is timed.
        let mut script = String::new();
        script.push_str(&format!(
            "pwd -P > {}\necho $$ > {}\n",
            sh_quoted(&text(&records.join("auth-cwd"))),
            sh_quoted(&text(&records.join("auth-pid"))),
        ));
        let mut vars = vec![
            ("FAKE_CLAUDE_VERSION", "2.1.332 (Claude Code)".to_owned()),
            ("FAKE_CLAUDE_AUTH_LOG", text(&records.join("auth.log"))),
            (
                "FAKE_CLAUDE_AUTH_ENV_NAMES_FILE",
                text(&records.join("auth-env-names")),
            ),
            (
                "FAKE_CLAUDE_AUTH_STATUS_FILE",
                text(&records.join("status.json")),
            ),
            (
                "FAKE_CLAUDE_AUTH_CHILD_PID_FILE",
                text(&records.join("auth-child-pid")),
            ),
            ("FAKE_CLAUDE_ARGS_FILE", text(&records.join("args"))),
            (
                "FAKE_CLAUDE_ENV_NAMES_FILE",
                text(&records.join("env-names")),
            ),
            ("FAKE_CLAUDE_PID_FILE", text(&records.join("pid"))),
        ];
        vars.extend(extra.iter().map(|(k, v)| (*k, (*v).to_owned())));
        for (name, value) in vars {
            script.push_str(&format!("export {name}={}\n", sh_quoted(&value)));
        }
        script.push_str(&format!("exec {} \"$@\"", sh_quoted(fake)));
        let claude = smithagents_test_support::shell_script(&bin.join("claude"), &script);
        let rules = SignInRules::new(vec![
            ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN),
            ProgramSignIn::from_rule(AgentProgram::Codex, &codex_rule()),
        ])?;
        Ok(Fx {
            _dir: dir,
            claude,
            records,
            home,
            rules,
        })
    }

    fn new(extra: &[(&str, &str)]) -> Fx {
        ok(Fx::build(extra), "the fixture")
    }

    /// The answer fake-claude prints.
    fn status(&self, json: &str) {
        ok(
            std::fs::write(self.records.join("status.json"), json),
            "writing the answer",
        );
    }

    /// A fixed snapshot of the daemon's environment: never the test's own,
    /// which may hold anything.
    fn snapshot(&self) -> Vec<(OsString, OsString)> {
        vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("HOME".into(), self.home.clone().into_os_string()),
            (
                "SMITHAGENTS_SECRET_FIXTURE__TOKEN".into(),
                "made-up-5ecret".into(),
            ),
        ]
    }

    async fn check(&self, given: &AgentEnv) -> StatusRun {
        run_auth_status_from(
            &self.claude,
            self.snapshot(),
            given,
            &self.rules,
            &[],
            &self.home,
            CHECK_TIMEOUT,
        )
        .await
    }

    fn read(&self, file: &str) -> String {
        ok(
            std::fs::read_to_string(self.records.join(file)),
            &format!("reading {file}"),
        )
    }
}

/// Whether the process still runs: a child that has ended but is not yet
/// reaped does not, it is looked at without reaping it.
fn pid_alive(pid: &str) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let pid = pid.parse().ok().and_then(Pid::from_raw);
    let pid = pid.unwrap_or_else(|| panic!("{pid:?} is not a pid"));
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), peek) {
        Ok(ended) => ended.is_none(),
        // Not a child of this process: a process the check started.
        Err(_) => test_kill_process(pid).is_ok(),
    }
}

#[tokio::test]
async fn auth_status_runs_with_the_agents_environment_and_reads_only_its_answer() {
    let fx = Fx::new(&[]);
    fx.status(r#"{"authMethod":"oauth_token","email":"owner@example.com","token":"LEAK-5ecret"}"#);
    let given = AgentEnv::new(vec![
        (
            "CLAUDE_CODE_OAUTH_TOKEN".into(),
            Secret::new("made-up-5ecret"),
        ),
        ("CODEX_API_KEY".into(), Secret::new("made-up-codex")),
    ]);
    let run = fx.check(&given).await;
    let StatusRun::Exited { code: 0, out } = run else {
        panic!("{run:?}")
    };
    assert_eq!(
        parse_status(&out).map(|r| r.auth_method),
        Some(Some(AuthMethod::OauthToken))
    );
    assert_eq!(fx.read("auth.log"), "auth status --json\n");
    let names = fx.read("auth-env-names");
    assert!(
        names.lines().any(|n| n == "CLAUDE_CODE_OAUTH_TOKEN"),
        "{names}"
    );
    assert!(
        names.lines().any(|n| n == "MISE_NOT_FOUND_AUTO_INSTALL"),
        "{names}"
    );
    assert!(
        !names
            .lines()
            .any(|n| n == "SMITHAGENTS_SECRET_FIXTURE__TOKEN"),
        "{names}"
    );
    assert!(
        !names.lines().any(|n| n == "CODEX_API_KEY"),
        "another program's given variable: {names}"
    );
    let cwd = ok(fx.home.canonicalize(), "the home");
    assert_eq!(fx.read("auth-cwd").trim_end(), text(&cwd));
    assert_eq!(in_effect(&given, &fx.rules), ["CLAUDE_CODE_OAUTH_TOKEN"]);
}

#[tokio::test]
async fn another_program_s_variable_in_the_daemon_s_own_environment_is_kept_as_for_a_turn() {
    // Decision 6: the check sees what a turn sees; `agent_process_env` drops
    // another program's GIVEN sign-in variables, not the daemon's own.
    let fx = Fx::new(&[]);
    fx.status(r#"{"authMethod":"claude.ai"}"#);
    let mut snapshot = fx.snapshot();
    snapshot.push(("CODEX_API_KEY".into(), "made-up-codex".into()));
    let run = run_auth_status_from(
        &fx.claude,
        snapshot,
        &AgentEnv::default(),
        &fx.rules,
        &[],
        &fx.home,
        CHECK_TIMEOUT,
    )
    .await;
    assert!(matches!(run, StatusRun::Exited { code: 0, .. }), "{run:?}");
    assert!(fx
        .read("auth-env-names")
        .lines()
        .any(|n| n == "CODEX_API_KEY"));
}

#[tokio::test]
async fn an_own_folder_check_gets_the_folder_and_not_the_daemons_own_sign_in_variable() {
    let fx = Fx::new(&[]);
    fx.status(r#"{"authMethod":"claude.ai"}"#);
    let mut snapshot = fx.snapshot();
    snapshot.push(("ANTHROPIC_API_KEY".into(), "made-up-key".into()));
    let folder = text(&fx.home.join("claude-config"));
    let given = AgentEnv::new(vec![("CLAUDE_CONFIG_DIR".into(), Secret::new(folder))]);
    let run = run_auth_status_from(
        &fx.claude,
        snapshot,
        &given,
        &fx.rules,
        &[],
        &fx.home,
        CHECK_TIMEOUT,
    )
    .await;
    assert!(matches!(run, StatusRun::Exited { code: 0, .. }), "{run:?}");
    let names = fx.read("auth-env-names");
    assert!(names.lines().any(|n| n == "CLAUDE_CONFIG_DIR"), "{names}");
    assert!(
        !names.lines().any(|n| n == "ANTHROPIC_API_KEY"),
        "the daemon's own key reached an own-folder check: {names}"
    );
    assert_eq!(in_effect(&given, &fx.rules), ["CLAUDE_CONFIG_DIR"]);
}

#[tokio::test]
async fn the_auth_branch_leaves_a_turn_s_records_alone() {
    let fx = Fx::new(&[]);
    fx.status(r#"{"authMethod":"claude.ai"}"#);
    assert!(matches!(
        fx.check(&AgentEnv::default()).await,
        StatusRun::Exited { code: 0, .. }
    ));
    for file in ["args", "env-names", "pid"] {
        assert!(
            !fx.records.join(file).exists(),
            "{file} was written by a check"
        );
    }
}

#[tokio::test]
async fn a_check_that_hangs_is_stopped_at_its_timeout() {
    // Wall-clock time (a process runs), so a short timeout: one second, long
    // enough for the stand-in to write its pid when the machine is busy.
    let fx = Fx::new(&[("FAKE_CLAUDE_AUTH_SLEEP", "30")]);
    let started = std::time::Instant::now();
    let run = run_auth_status_from(
        &fx.claude,
        fx.snapshot(),
        &AgentEnv::default(),
        &fx.rules,
        &[],
        &fx.home,
        Duration::from_secs(1),
    )
    .await;
    assert!(matches!(run, StatusRun::TimedOut), "{run:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    // The leader, and the sleeping child it started: only the group's kill
    // ends the child.
    for file in ["auth-pid", "auth-child-pid"] {
        let pid = fx.read(file);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while pid_alive(pid.trim()) {
            assert!(
                std::time::Instant::now() < deadline,
                "the process {pid} ({file}) outlived the check's timeout"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test]
async fn exit_one_too_much_and_a_missing_program_have_their_endings() {
    let fx = Fx::new(&[("FAKE_CLAUDE_AUTH_STATUS_EXIT", "1")]);
    assert!(matches!(
        fx.check(&AgentEnv::default()).await,
        StatusRun::Exited { code: 1, .. }
    ));
    let fx = Fx::new(&[]);
    fx.status(&format!(
        r#"{{"authMethod":"claude.ai","pad":"{}"}}"#,
        "x".repeat(70_000)
    ));
    assert!(matches!(
        fx.check(&AgentEnv::default()).await,
        StatusRun::TooMuch
    ));
    let nothing = fx.home.join("no-claude-here");
    let run = run_auth_status_from(
        &nothing,
        fx.snapshot(),
        &AgentEnv::default(),
        &fx.rules,
        &[],
        &fx.home,
        CHECK_TIMEOUT,
    )
    .await;
    assert!(matches!(run, StatusRun::NotFound), "{run:?}");
}

#[tokio::test]
async fn the_real_signed_out_answer_is_exit_one_with_the_json() {
    // R2: signed out is exit 1 WITH the object on stdout, not an empty one.
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude_auth_status_none.json"
    );
    let fx = Fx::new(&[
        ("FAKE_CLAUDE_AUTH_STATUS_FILE", fixture),
        ("FAKE_CLAUDE_AUTH_STATUS_EXIT", "1"),
    ]);
    let run = fx.check(&AgentEnv::default()).await;
    let StatusRun::Exited { code: 1, out } = &run else {
        panic!("{run:?}")
    };
    assert!(!out.is_empty());
    let checked = outcome(&[], None, run, chrono::Utc::now(), None, true);
    assert_eq!(checked.state, SignInState::SignedOut);
}

#[tokio::test]
async fn a_status_run_over_a_real_answer_never_shows_its_paths() {
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude_auth_status_api_key.json"
    );
    let fx = Fx::new(&[("FAKE_CLAUDE_AUTH_STATUS_FILE", fixture)]);
    let run = fx.check(&AgentEnv::default()).await;
    assert!(matches!(run, StatusRun::Exited { code: 0, .. }), "{run:?}");
    assert!(!format!("{run:?}").contains("/path/to"));
    let checked = outcome(&[], None, run, chrono::Utc::now(), None, true);
    assert_eq!(checked.state, SignInState::SignedIn);
    assert!(!format!("{checked:?}").contains("/path/to"));
}
