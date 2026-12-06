//! The sign-ins calls against the real `smithagentsd`. The daemon runs only
//! `fake-claude`, through a wrapper the test writes in its own 0700 folder, and
//! neither agy nor Codex (`no_agy_or_codex`); never a real `claude`. The
//! wrapper exports the three files `fake-claude`'s `auth` branch reads and
//! writes, all in that folder.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use smithagents_client::{Client, ClientError, SpawnOptions};
use smithagents_core::sign_ins::{SignInState, SignInsOverview};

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
        let wrapper = shell_script(
            &folder.join("claude"),
            &format!(
                "export FAKE_CLAUDE_AUTH_STATUS_FILE='{}'\n\
                 export FAKE_CLAUDE_AUTH_LOG='{}'\n\
                 export FAKE_CLAUDE_AUTH_ENV_NAMES_FILE='{}'\n\
                 exec '{}' \"$@\"",
                status.display(),
                folder.join("auth-log").display(),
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
        }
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
    d.client
        .check_sign_ins(Some("agents:claude_code"))
        .await
        .unwrap();
    let row = d
        .until("Claude Code is checked", |o| {
            o.sign_ins[0].state == SignInState::SignedIn
        })
        .await;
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
    d.client
        .check_sign_ins(Some("agents:claude_code"))
        .await
        .unwrap();
    d.until("Claude Code is checked", |o| {
        o.sign_ins[0].state == SignInState::SignedIn
    })
    .await;
    let names = d.auth_env_names();
    assert!(names.iter().any(|n| n == "HOME"), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("SMITHAGENTS_SECRET_")),
        "{names:?}"
    );
}
