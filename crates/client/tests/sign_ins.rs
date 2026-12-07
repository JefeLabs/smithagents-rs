//! The sign-ins calls against the real `smithagentsd`. The daemon runs only
//! `fake-claude`, through a wrapper the test writes in its own 0700 folder, and
//! neither agy nor Codex (`no_agy_or_codex`); never a real `claude`. The
//! wrapper exports the three files `fake-claude`'s `auth` branch reads and
//! writes, all in that folder.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures::StreamExt;
use serde_json::json;
use smithagents_client::{Client, ClientError, EventStreamError, SpawnOptions};
use smithagents_core::agent::AgentProgram;
use smithagents_core::daemon::read_lockfile;
use smithagents_core::event::Event;
use smithagents_core::sign_ins::{
    SignIn, SignInChoice, SignInHoldReason, SignInState, SignInsOverview,
};

use common::{
    chmod, daemon_bin, ensure_ready, fake_claude, no_agy_or_codex, shell_script, stop_daemon,
    TestHome, READY_PATIENCE,
};

#[track_caller]
fn assert_api(err: &ClientError, status: u16, code: &str, message: &str) {
    match err {
        ClientError::Api {
            status: got,
            code: got_code,
            message: got_message,
        } => assert_eq!(
            (*got, got_code.as_str(), got_message.as_str()),
            (status, code, message)
        ),
        other => panic!("not an answer of the daemon: {other:?}"),
    }
}

/// A daemon of a scratch home that runs only `fake-claude`, through a wrapper.
struct Daemon {
    home: TestHome,
    client: Client,
    options: SpawnOptions,
    /// `FAKE_CLAUDE_AUTH_ENV_NAMES_FILE`.
    env_names: PathBuf,
    /// `FAKE_CLAUDE_AUTH_STATUS_FILE`: what `auth status` prints.
    status: PathBuf,
    /// `FAKE_CLAUDE_AUTH_LOG`: each run of `claude auth`, one line.
    auth_log: PathBuf,
}

/// The row of Claude Code.
const CLAUDE: &str = "agents:claude_code";

/// The row of Claude Code in `overview`.
fn claude_row(overview: &SignInsOverview) -> &SignIn {
    overview
        .sign_ins
        .iter()
        .find(|row| row.id == CLAUDE)
        .unwrap_or_else(|| panic!("no row {CLAUDE}: {overview:?}"))
}

impl Daemon {
    /// Starts the daemon with `env` added to its environment.
    async fn start(env: &[(&str, &str)]) -> Daemon {
        let home = TestHome::new();
        fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("could not make the home: {e}"));
        let folder = home.scratch().join("stand-ins");
        fs::create_dir(&folder).unwrap_or_else(|e| panic!("could not make the folder: {e}"));
        chmod(&folder, 0o700);
        let status = folder.join("auth-status.json");
        fs::write(&status, r#"{"authMethod":"claude.ai"}"#)
            .unwrap_or_else(|e| panic!("could not write the status: {e}"));
        let env_names = folder.join("auth-env-names");
        let auth_log = folder.join("auth-log");
        let wrapper = shell_script(
            &folder.join("claude"),
            &format!(
                "export FAKE_CLAUDE_AUTH_STATUS_FILE='{}'\n\
                 export FAKE_CLAUDE_AUTH_LOG='{}'\n\
                 export FAKE_CLAUDE_AUTH_ENV_NAMES_FILE='{}'\n\
                 exec '{}' \"$@\"",
                status.display(),
                auth_log.display(),
                env_names.display(),
                fake_claude().display(),
            ),
        );
        let user = home.scratch().join("user");
        fs::create_dir(&user).unwrap_or_else(|e| panic!("could not make the user dir: {e}"));
        let mut args = vec!["--claude-bin".into(), wrapper.into()];
        args.extend(no_agy_or_codex(home.path()));
        let mut vars: Vec<(String, String)> = vec![
            ("HOME".into(), user.display().to_string()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ];
        vars.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let options = SpawnOptions {
            args,
            env: vars
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        };
        let client = ensure_ready(&home, daemon_bin(), &options).await;
        Daemon {
            home,
            client,
            options,
            env_names,
            status,
            auth_log,
        }
    }

    /// Rewrites what the next `auth status` prints.
    fn status(&self, text: &str) {
        fs::write(&self.status, text).unwrap_or_else(|e| panic!("could not write the status: {e}"));
    }

    /// Each run of `claude auth` so far, its arguments joined by spaces.
    fn auth_log(&self) -> Vec<String> {
        fs::read_to_string(&self.auth_log)
            .map(|log| log.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// Claude Code's row once the start's check of it has ended.
    async fn settled(&self) -> SignIn {
        let overview = self
            .until("the start's check of Claude Code ended", |o| {
                let row = claude_row(o);
                !row.checking && row.checked_at.is_some()
            })
            .await;
        claude_row(&overview).clone()
    }

    /// Asks for a check of `id` (every row for `None`) and waits for the end
    /// of one that began after the call: Claude Code's `checked_at` is later
    /// than it was before the call, so the answer is shown to start a check
    /// and never to be the start's own.
    async fn check(&self, id: Option<&str>) -> SignInsOverview {
        let before = self.settled().await.checked_at;
        self.client
            .check_sign_ins(id)
            .await
            .unwrap_or_else(|e| panic!("the check could not be asked: {e}"));
        self.until("a check began after the call and ended", |o| {
            let row = claude_row(o);
            !row.checking && row.checked_at > before
        })
        .await
    }

    /// The answer of `GET path`, as the daemon wrote it: the typed client
    /// would drop what it does not know.
    async fn get_text(&self, path: &str) -> String {
        let info = read_lockfile(self.home.path())
            .unwrap_or_else(|e| panic!("the lockfile could not be read: {e}"))
            .unwrap_or_else(|| panic!("no daemon runs"));
        let http = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap_or_else(|e| panic!("no client: {e}"));
        let answer = http
            .get(format!("http://127.0.0.1:{}{path}", info.port))
            .bearer_auth(info.token.expose())
            .send()
            .await
            .unwrap_or_else(|e| panic!("GET {path}: {e}"));
        assert_eq!(answer.status().as_u16(), 200, "GET {path}");
        answer
            .text()
            .await
            .unwrap_or_else(|e| panic!("GET {path} had no text: {e}"))
    }

    /// Every event the daemon still holds, as the stream gives them, until
    /// the stream is silent for a moment.
    async fn events(&self) -> Vec<Event> {
        let mut stream = self
            .client
            .events_until_silent(Some(0), Duration::from_millis(500))
            .await
            .unwrap_or_else(|e| panic!("the events could not be read: {e}"));
        let mut seen = Vec::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(event) => seen.push(event),
                Err(EventStreamError::Silent(_)) => break,
                Err(e) => panic!("the event stream failed: {e}"),
            }
        }
        seen
    }

    /// The bytes of the home's four database files (the state database, the
    /// plugin cache and the `-wal` file of each), by path; one that is not
    /// there is skipped.
    fn database_files(&self) -> Vec<(String, Vec<u8>)> {
        ["smithagents.db", "smithagents-cache.db"]
            .iter()
            .flat_map(|name| [name.to_string(), format!("{name}-wal")])
            .filter_map(|name| {
                let path = self.home.path().join(name);
                let bytes = fs::read(&path).ok()?;
                Some((path.display().to_string(), bytes))
            })
            .collect()
    }

    /// Stops the daemon and reads its whole log.
    fn stop_and_log(&self) -> String {
        stop_daemon(self.home.path());
        self.home.log()
    }

    /// Stops the daemon, then starts it again on the same home and options.
    async fn restart(&mut self) {
        stop_daemon(self.home.path());
        self.client = ensure_ready(&self.home, daemon_bin(), &self.options).await;
    }

    /// The overview once `done` says so, read again every 50 ms for up to
    /// `READY_PATIENCE`; panics with what it last saw.
    async fn until(&self, what: &str, done: impl Fn(&SignInsOverview) -> bool) -> SignInsOverview {
        let deadline = Instant::now() + READY_PATIENCE;
        loop {
            let overview = self
                .client
                .sign_ins()
                .await
                .unwrap_or_else(|e| panic!("the sign-ins could not be read: {e}"));
            if done(&overview) {
                return overview;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {overview:?}\n{}",
                self.home.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The names of the environment of the last `auth status`, one a line.
    fn auth_env_names(&self) -> Vec<String> {
        fs::read_to_string(&self.env_names)
            .unwrap_or_else(|e| panic!("the check wrote no names: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[tokio::test]
async fn the_client_reads_checks_and_sets_the_interval() {
    let d = Daemon::start(&[]).await;
    let o = d.client.sign_ins().await.unwrap();
    assert_eq!(
        (o.interval_mins, o.sign_ins[0].id.as_str()),
        (Some(15), "agents:claude_code")
    );
    // The call starts a check: the row's time moves past the start's.
    let row = d.check(Some("agents:claude_code")).await;
    assert_eq!(row.sign_ins[0].state, SignInState::SignedIn);
    assert_eq!(
        row.sign_ins[0]
            .agents
            .as_ref()
            .unwrap()
            .auth_method
            .as_deref(),
        Some("claude.ai")
    );
    assert_api(
        &d.client
            .check_sign_ins(Some("plugin:nope"))
            .await
            .unwrap_err(),
        404,
        "sign_in_not_found",
        "no sign-in by that id",
    );
    d.client.check_sign_ins(None).await.unwrap();
    d.client.set_sign_in_interval(None).await.unwrap();
    assert_eq!(d.client.sign_ins().await.unwrap().interval_mins, None);
    assert_api(
        &d.client.set_sign_in_interval(Some(7)).await.unwrap_err(),
        400,
        "invalid_interval",
        "The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.",
    );
}

#[tokio::test]
async fn the_interval_outlives_a_restart() {
    let mut d = Daemon::start(&[]).await;
    d.client.set_sign_in_interval(Some(60)).await.unwrap();
    d.restart().await;
    assert_eq!(d.client.sign_ins().await.unwrap().interval_mins, Some(60));
}

#[tokio::test]
async fn the_daemon_s_own_check_never_passes_a_smithagents_secret_variable() {
    let d = Daemon::start(&[("SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN", "made-up-5ecret")]).await;
    let row = d.check(Some("agents:claude_code")).await;
    assert_eq!(row.sign_ins[0].state, SignInState::SignedIn);
    let names = d.auth_env_names();
    assert!(names.iter().any(|n| n == "HOME"), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("SMITHAGENTS_SECRET_")),
        "{names:?}"
    );
}

/// What the stand-in prints for a made-up account that is also made to leak:
/// a token and a folder that must reach nothing.
const LEAKY_STATUS: &str = r#"{"authMethod":"claude.ai","email":"owner@example.com","orgName":"Example Org","subscriptionType":"max","token":"LEAK-5ecret","configDirectory":"/path/to/LEAK-5ecret-dir"}"#;

/// The text of each of `files`, by path.
fn texts(files: Vec<(String, Vec<u8>)>) -> Vec<(String, String)> {
    files
        .into_iter()
        .map(|(path, bytes)| (path, String::from_utf8_lossy(&bytes).into_owned()))
        .collect()
}

#[tokio::test]
async fn a_check_never_signs_in_and_nothing_it_printed_leaves_the_daemon() {
    // The stand-in's status holds the markers, and it writes
    // `LEAK-5ecret-stderr` on standard error at every `auth` run.
    let d = Daemon::start(&[]).await;
    d.status(LEAKY_STATUS);
    d.check(None).await;
    d.until("every row was checked", |o| {
        o.sign_ins
            .iter()
            .all(|row| !row.checking && row.checked_at.is_some())
    })
    .await;

    // The account is in the GET answer, and only there.
    let get = d.get_text("/v1/sign-ins").await;
    assert!(
        get.contains("owner@example.com") && get.contains("Example Org"),
        "{get}"
    );
    let events = serde_json::to_string(&d.events().await)
        .unwrap_or_else(|e| panic!("the events are not text: {e}"));
    let running = d.database_files();
    let log = d.stop_and_log();
    let databases: Vec<(String, String)> =
        texts(running.into_iter().chain(d.database_files()).collect());
    assert!(
        databases
            .iter()
            .any(|(path, _)| path.ends_with("smithagents.db")),
        "{:?}",
        databases.iter().map(|(path, _)| path).collect::<Vec<_>>()
    );
    for marker in ["LEAK-5ecret", "/path/to/LEAK-5ecret-dir"] {
        assert!(!get.contains(marker), "{marker} is in the answer");
        assert!(!events.contains(marker), "{marker} is in an event");
        assert!(!log.contains(marker), "{marker} is in the log:\n{log}");
        for (path, text) in &databases {
            assert!(!text.contains(marker), "{marker} is in {path}");
        }
    }
    for account in ["owner@example.com", "Example Org"] {
        assert!(!events.contains(account), "{account} is in an event");
        assert!(!log.contains(account), "{account} is in the log:\n{log}");
        for (path, text) in &databases {
            assert!(!text.contains(account), "{account} is in {path}");
        }
    }
    // The log says what happened, in its words only: the first end of the
    // row, at info.
    assert!(
        log.lines()
            .any(|l| l.contains(CLAUDE) && l.contains("end=checked")),
        "{log}"
    );

    // Nothing but a status was ever asked.
    let asked = d.auth_log();
    assert!(
        !asked.is_empty() && asked.iter().all(|line| line == "auth status --json"),
        "{asked:?}"
    );
}

#[tokio::test]
async fn an_email_too_long_or_on_two_lines_is_not_shown() {
    let d = Daemon::start(&[]).await;
    let long = format!("{}@example.com", "a".repeat(290));
    for email in [long.as_str(), "owner@example.com\nx"] {
        // `serde_json` escapes the line break, as the program would.
        d.status(&json!({"authMethod": "claude.ai", "email": email}).to_string());
        let o = d.check(Some(CLAUDE)).await;
        let agents = claude_row(&o)
            .agents
            .clone()
            .unwrap_or_else(|| panic!("no agents reading: {o:?}"));
        assert_eq!(
            (agents.auth_method.as_deref(), agents.account),
            (Some("claude.ai"), None),
            "{email:?}"
        );
    }
}

#[tokio::test]
async fn assign_agents_sends_the_body_the_design_names() {
    let d = Daemon::start(&[]).await;
    d.settled().await;
    d.client
        .assign_agents(
            AgentProgram::ClaudeCode,
            SignInChoice::OwnFolder,
            Some("  Max (personal)  "),
            Some("2026-12-01"),
        )
        .await
        .unwrap_or_else(|e| panic!("the assignment was refused: {e}"));
    // The row says what was assigned (the label trimmed), and the row was
    // checked again at once: `checking`, or already ended.
    let overview = d
        .until("the assignment is shown", |o| {
            claude_row(o)
                .agents
                .as_ref()
                .is_some_and(|a| a.choice == SignInChoice::OwnFolder)
        })
        .await;
    let agents = claude_row(&overview).agents.clone();
    let agents = agents.unwrap_or_else(|| panic!("no agents reading: {overview:?}"));
    assert_eq!(agents.label.as_deref(), Some("Max (personal)"));
    assert_eq!(
        agents.assigned_on.map(|day| day.to_string()).as_deref(),
        Some("2026-12-01")
    );
    let folder = d.home.path().join("claude-config");
    assert!(folder.is_dir(), "the daemon made its own folder");
    // The choice is kept across a restart.
    let mut d = d;
    d.restart().await;
    let again = d.client.sign_ins().await.unwrap_or_else(|e| panic!("{e}"));
    let kept = claude_row(&again).agents.clone();
    assert_eq!(
        kept.map(|a| a.choice),
        Some(SignInChoice::OwnFolder),
        "{again:?}"
    );
}

#[tokio::test]
async fn sign_agents_out_signs_the_daemons_own_folder_out_and_the_row_reads_it() {
    let d = Daemon::start(&[]).await;
    d.settled().await;
    // The machine's own login is never signed out from here.
    assert_api(
        &d.client
            .sign_agents_out(AgentProgram::ClaudeCode)
            .await
            .unwrap_err(),
        409,
        "not_own_folder",
        "Only this daemon's own sign-in folder can be signed out from here.",
    );
    assert!(d.auth_log().iter().all(|line| line != "auth logout"));

    d.client
        .assign_agents(
            AgentProgram::ClaudeCode,
            SignInChoice::OwnFolder,
            None,
            None,
        )
        .await
        .unwrap_or_else(|e| panic!("the assignment was refused: {e}"));
    d.until("the assignment is shown and checked", |o| {
        let row = claude_row(o);
        let own = row
            .agents
            .as_ref()
            .is_some_and(|a| a.choice == SignInChoice::OwnFolder);
        own && !row.checking && row.state == SignInState::SignedIn
    })
    .await;

    // The stand-in's logout writes the signed-out answer the check reads next.
    d.client
        .sign_agents_out(AgentProgram::ClaudeCode)
        .await
        .unwrap_or_else(|e| panic!("the sign-out was refused: {e}"));
    let overview = d
        .until("the row reads signed out and holds the program", |o| {
            let row = claude_row(o);
            !row.checking
                && row.state == SignInState::SignedOut
                && row
                    .agents
                    .as_ref()
                    .and_then(|a| a.hold.as_ref())
                    .is_some_and(|hold| hold.reason == SignInHoldReason::SignedOut)
        })
        .await;
    assert_eq!(claude_row(&overview).state, SignInState::SignedOut);
    let log = d.auth_log();
    assert_eq!(log.iter().filter(|line| *line == "auth logout").count(), 1);
    let tail: Vec<&str> = log.iter().rev().take(2).rev().map(String::as_str).collect();
    assert_eq!(tail, ["auth logout", "auth status --json"]);
}

#[tokio::test]
async fn the_clients_error_carries_the_daemons_code() {
    let d = Daemon::start(&[]).await;
    let long = "a".repeat(61);
    assert_api(
        &d.client
            .assign_agents(
                AgentProgram::ClaudeCode,
                SignInChoice::Machine,
                Some(&long),
                None,
            )
            .await
            .unwrap_err(),
        400,
        "invalid_label",
        "A label is 1 to 60 characters on one line.",
    );
    assert_api(
        &d.client
            .assign_agents(
                AgentProgram::ClaudeCode,
                SignInChoice::Machine,
                None,
                Some("2999-01-01"),
            )
            .await
            .unwrap_err(),
        400,
        "invalid_date",
        "The date is YYYY-MM-DD and not after today.",
    );
    assert_api(
        &d.client
            .assign_agents(AgentProgram::Agy, SignInChoice::OwnFolder, None, None)
            .await
            .unwrap_err(),
        409,
        "own_folder_not_offered",
        "agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead.",
    );
}
