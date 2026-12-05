//! Secrets through the client, against the real `smithagentsd`: the four
//! calls on the installed wasm fixture's `token`, the three on a variable of
//! the agent's environment, the process-level proof that no secret's value
//! (nor a variable's name) reaches the daemon's log, an answer or an event,
//! and that a check alone brings back a plugin held for a missing secret
//! (which needs the daemon to connect its secrets service to its manager).
//!
//! Every program the daemon runs here is a script the test wrote. A check is
//! only ever asked for the fixture or the agent's environment, never of
//! everything (`{}`): a built-in
//! plugin beside the daemon binary could have a `from_command` naming a
//! program of the machine's. The fixture is installed, so no command of its
//! own is run for it, and every command pointer names a script in the test's
//! scratch `bin` by its path. The daemon's `PATH` starts with that `bin`,
//! where `gh`, `claude`, `mise` and `agent-browser` only record that they
//! ran, so a command looked for by name is found there first; its `HOME`,
//! `MISE_DATA_DIR` and `XDG_DATA_HOME` are scratch folders, so the places of
//! the search that are in a home are the test's too.
//!
//! Every fake value holds [`FAKE`], so one search of the log, the answers
//! and the events finds any of them.

mod common;

use std::fmt::Debug;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::Method;
use serde_json::{json, Value};
use smithagents_client::{Client, ClientError, SpawnOptions};
use smithagents_core::daemon::{read_lockfile, DaemonToken};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_core::secrets::{
    FileState, PointerInput, SecretOrigin, SecretState, SecretStatus, SecretsOverview,
};

use common::{
    chmod, daemon_bin, ensure_ready, install_plugin, shell_script, stop_daemon, TestHome,
};

const PATIENCE: Duration = Duration::from_secs(60);
const FIXTURE: &str = "fixture-wasm";
/// Held by every fake value the tests give the daemon: a variable's value,
/// what a command prints, a command's argument, and text pasted into the
/// file or into a request.
const FAKE: &str = "5ecret";
/// The first line of a `secrets.toml` the daemon makes.
const HEADER: &str = "# Where SmithAgents finds secrets. Pointers only: never put a value here.";
/// A token pasted where a variable's name belongs: a name by the rule, and
/// never a set variable.
const PASTED_NAME: &str = "ghp_fake5ecret0000000000000000000000000000";
/// A token-like text pasted where a provider's id belongs: a plugin id by the
/// rule, and no plugin's.
const PASTED_PROVIDER: &str = "fake-5ecret-vault";
/// A token-like text pasted where a provider's reference belongs: a reference
/// by the rule.
const PASTED_REFERENCE: &str = "team/ref-5ecret0000000000000000000000000";

const POINTER_BODY: &str = r#"the body must be {"kind": "env", "name": ...} or {"kind": "provider", "provider": ..., "reference": ...}"#;
const CHECK_BODY: &str = r#"the body must be {}, {"plugin_id": "<id>"} or {"agent_env": true}"#;
const BAD_NAME: &str = "A variable's name is a letter or _, then up to 127 letters, digits or _.";
const RESERVED: &str = "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the daemon's: \
                        an agent's variable cannot have one.";
const NO_VARIABLE: &str = "no variable of that name";
const BAD_REFERENCE: &str =
    "A reference is 1 to 1024 characters, holds no control character and does not begin with -.";
const BAD_PROVIDER: &str = "A provider is named by its plugin id.";
const BY_HAND: &str = "A command pointer is written in secrets.toml on the daemon's machine.";
const NO_PROVIDER: &str = "no plugin by that name provides secrets";
const NOT_DECLARED: &str = "the plugin declares no secret with that key";

/// The programs the rules forbid a test to run; the scratch `bin` has a
/// recorder of each.
const RECORDED: [&str; 4] = ["gh", "claude", "mise", "agent-browser"];

async fn within<T>(what: &str, fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

fn env(name: &str) -> PointerInput {
    PointerInput::Env { name: name.into() }
}

fn provider(provider: &str, reference: &str) -> PointerInput {
    PointerInput::Provider {
        provider: provider.into(),
        reference: reference.into(),
    }
}

/// The fixture's `token` in an overview.
fn token(o: &SecretsOverview) -> &SecretStatus {
    let ours = o
        .plugins
        .iter()
        .find(|p| p.plugin_id == FIXTURE)
        .unwrap_or_else(|| panic!("the fixture is listed: {o:?}"));
    assert_eq!(ours.secrets.len(), 1, "{ours:?}");
    assert_eq!(ours.secrets[0].key, "token");
    &ours.secrets[0]
}

/// `path` as a TOML string.
fn toml_string(path: &Path) -> String {
    let text = path.to_str().expect("a UTF-8 scratch path");
    assert!(!text.contains(['"', '\\']), "{text}");
    format!("\"{text}\"")
}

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

/// A daemon of a scratch home with the fixture installed, and everything the
/// test saw of it.
struct Daemon {
    home: TestHome,
    client: Client,
    token: DaemonToken,
    port: u16,
    /// `<scratch>/bin`: the test's commands, first on the daemon's `PATH`.
    bin: PathBuf,
    /// What a recorder writes when anything runs it.
    runs: PathBuf,
    /// Every answer (a raw body, or the decoded answer's `Debug`) and every
    /// event, for the last search.
    seen: Vec<String>,
}

impl Daemon {
    /// The fixture installed, `env` added to the daemon's environment, and its
    /// command search kept in the scratch directory (see the file's doc).
    /// The fixture's daemon variable is set empty, which counts as not set,
    /// so no variable of the machine's stands in for an entry.
    async fn start(env: &[(&str, &str)]) -> Daemon {
        let bin_path = daemon_bin();
        let home = TestHome::new();
        fs::create_dir_all(home.path()).unwrap();
        install_plugin(home.path());
        let scratch = home.scratch().to_owned();
        let bin = scratch.join("bin");
        fs::create_dir(&bin).unwrap();
        chmod(&bin, 0o755);
        let runs = scratch.join("runs");
        for name in RECORDED {
            shell_script(
                &bin.join(name),
                &format!("echo {name} >> '{}'\nexit 1", runs.display()),
            );
        }
        let user = scratch.join("user");
        fs::create_dir(&user).unwrap();
        let mut vars = vec![
            (
                "PATH".to_string(),
                format!("{}:/usr/bin:/bin", bin.display()),
            ),
            ("HOME".to_string(), user.display().to_string()),
            (
                "MISE_DATA_DIR".to_string(),
                scratch.join("mise").display().to_string(),
            ),
            (
                "XDG_DATA_HOME".to_string(),
                scratch.join("data").display().to_string(),
            ),
            (
                "SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN".to_string(),
                String::new(),
            ),
        ];
        vars.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let options = SpawnOptions {
            args: vec![],
            env: vars
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        };
        let client = ensure_ready(&home, bin_path, &options).await;
        let info = read_lockfile(home.path()).unwrap().expect("a lockfile");
        Daemon {
            home,
            client,
            token: info.token,
            port: info.port,
            bin,
            runs,
            seen: Vec::new(),
        }
    }

    fn keep(&mut self, answer: &impl Debug) {
        self.seen.push(format!("{answer:?}"));
    }

    fn file(&self) -> PathBuf {
        self.home.path().join("secrets.toml")
    }

    fn file_text(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }

    /// Replaces `secrets.toml` as an editor that saves by rename does: a new
    /// file of mode 0600, which the daemon sees at its next read.
    fn write_file(&self, text: &str) {
        let new = self.home.path().join("secrets.toml.by-hand");
        fs::write(&new, text).unwrap();
        chmod(&new, 0o600);
        fs::rename(&new, self.file()).unwrap();
    }

    /// A request with the daemon's token, sent as the typed client cannot
    /// send it: the answer's status and its body, kept as text.
    async fn raw(&mut self, method: Method, path: &str, body: &str) -> (u16, Value) {
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let answer = http
            .request(method, format!("http://127.0.0.1:{}{path}", self.port))
            .bearer_auth(self.token.expose())
            .body(body.to_owned())
            .send()
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let text = answer.text().await.unwrap();
        self.seen.push(text.clone());
        let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (status, value)
    }

    /// `GET /v1/secrets`, its body kept as it came.
    async fn overview(&mut self) -> SecretsOverview {
        let (status, body) = self.raw(Method::GET, "/v1/secrets", "").await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_value(body).unwrap()
    }

    /// `POST /v1/secrets/check` of the fixture only, its body kept as it came.
    async fn check(&mut self) -> SecretsOverview {
        let (status, body) = self
            .raw(
                Method::POST,
                "/v1/secrets/check",
                &json!({ "plugin_id": FIXTURE }).to_string(),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_value(body).unwrap()
    }

    /// The fixture's status once `done` says so, each one read kept.
    async fn plugin_until(
        &mut self,
        what: &str,
        done: impl Fn(&PluginStatus) -> bool,
    ) -> PluginStatus {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let status = self.client.plugin(FIXTURE).await.unwrap();
            self.keep(&status);
            if done(&status) {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {status:?}\n{}",
                self.home.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Every event the daemon published so far, from its first (it keeps the
    /// latest 4096 for a client that comes back), each one kept.
    async fn events(&mut self) -> Vec<Event> {
        let latest = self.client.health().await.unwrap().latest_seq;
        let mut stream = self.client.events(Some(0)).await.unwrap();
        let mut all: Vec<Event> = Vec::new();
        while all.last().map_or(0, |e| e.seq) < latest {
            let event = within("the next event", stream.next())
                .await
                .expect("the event stream stays open")
                .expect("unexpected event stream error");
            all.push(event);
        }
        for event in &all {
            self.keep(event);
        }
        all
    }

    /// Stops the daemon, then looks for the daemon's token and a fake value in
    /// its whole log (which must hold each of `logged`, so the log is the one
    /// that was written), for a fake value in every answer and every event,
    /// and for a run of a recorder. An answer may name the pasted texts
    /// ([`PASTED_NAME`], [`PASTED_PROVIDER`], [`PASTED_REFERENCE`]): the
    /// overview names what an entry holds, as the owner wrote it, to the
    /// owner's app. The log, which outlives the file's fix, is searched with
    /// nothing taken out.
    fn holds_no_value(self, logged: &[&str]) {
        stop_daemon(self.home.path());
        let log = self.home.log();
        // First, so that no message below prints the token.
        assert!(
            !log.contains(self.token.expose()),
            "the token is in the daemon's log"
        );
        for line in ["listening on 127.0.0.1", "shutting down"]
            .iter()
            .chain(logged)
        {
            assert!(log.contains(line), "the log has no {line:?}:\n{log}");
        }
        assert!(
            !log.contains(FAKE),
            "a value is in the daemon's log:\n{log}"
        );
        assert!(self.seen.len() > 5, "{:?}", self.seen);
        for seen in &self.seen {
            let seen = seen
                .replace(PASTED_NAME, "")
                .replace(PASTED_PROVIDER, "")
                .replace(PASTED_REFERENCE, "");
            assert!(!seen.contains(FAKE), "a value is in an answer: {seen}");
        }
        assert!(
            !self.runs.exists(),
            "the daemon ran a program it should not have: {}",
            fs::read_to_string(&self.runs).unwrap_or_default()
        );
    }
}

#[tokio::test]
async fn a_client_reads_checks_sets_and_removes_a_pointer_and_the_daemon_logs_no_value() {
    let mut d = Daemon::start(&[("A1_CLIENT_SECRET_VAR", "client-5ecret")]).await;
    let client = d.client.clone();

    let o = client.secrets().await.unwrap();
    d.keep(&o);
    assert_eq!(o.file.state, FileState::Missing);
    let ours = token(&o);
    assert_eq!(
        (&ours.origin, ours.state, ours.checked_at),
        (&SecretOrigin::None, SecretState::Unchecked, None)
    );

    let status = client
        .set_plugin_secret(FIXTURE, "token", &env("A1_CLIENT_SECRET_VAR"))
        .await
        .unwrap();
    d.keep(&status);
    assert_eq!(
        status.origin,
        SecretOrigin::Env {
            name: "A1_CLIENT_SECRET_VAR".into()
        }
    );
    assert_eq!(
        (status.state, status.message.as_deref()),
        (SecretState::Ok, None)
    );
    assert!(status.checked_at.is_some(), "{status:?}");
    let written =
        format!("{HEADER}\n\n[fixture-wasm]\ntoken = {{ env = \"A1_CLIENT_SECRET_VAR\" }}\n");
    assert_eq!(d.file_text(), written);
    let mode = fs::metadata(d.file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // Never `None` here: see the file's doc.
    let o = client.check_secrets(Some(FIXTURE)).await.unwrap();
    d.keep(&o);
    assert_eq!(token(&o).state, SecretState::Ok);

    let err = client
        .set_plugin_secret(FIXTURE, "token", &provider("fake-vault", "team/x"))
        .await
        .unwrap_err();
    d.keep(&err);
    assert_api(&err, 400, "unknown_provider", NO_PROVIDER);
    assert_eq!(d.file_text(), written, "a refused pointer writes nothing");

    let status = client.remove_plugin_secret(FIXTURE, "token").await.unwrap();
    d.keep(&status);
    assert_eq!(
        (&status.origin, status.state, status.message.as_deref()),
        (
            &SecretOrigin::None,
            SecretState::NotSet,
            Some("nothing is configured for it")
        )
    );
    // Its last key gone, the table goes; the comment line stays.
    assert_eq!(d.file_text(), format!("{HEADER}\n\n"));

    // An id or a key names no other route: unencoded, `a/b` and `a?b` would.
    for odd in ["a/b", "..", ".", "a?b", ""] {
        let not_found = |what: &str, err: ClientError| {
            let expected = if matches!(odd, "" | "." | "..") {
                matches!(&err, ClientError::InvalidPathSegment)
            } else {
                matches!(&err, ClientError::Api { status: 404, .. })
            };
            assert!(expected, "{what} {odd:?}: {err:?}");
        };
        let err = client.remove_plugin_secret(odd, "token").await.unwrap_err();
        not_found("remove of plugin", err);
        let err = client.remove_plugin_secret(FIXTURE, odd).await.unwrap_err();
        not_found("remove of key", err);
        let err = client
            .set_plugin_secret(odd, "token", &env("A1_CLIENT_SECRET_VAR"))
            .await
            .unwrap_err();
        not_found("set of plugin", err);
        let err = client
            .set_plugin_secret(FIXTURE, odd, &env("A1_CLIENT_SECRET_VAR"))
            .await
            .unwrap_err();
        not_found("set of key", err);
        // In the body, any id is one: none is a plugin.
        let err = client.check_secrets(Some(odd)).await.unwrap_err();
        assert_api(&err, 404, "plugin_not_found", "no such plugin");
    }
    assert_eq!(d.file_text(), format!("{HEADER}\n\n"));

    let events = d.events().await;
    assert!(
        events
            .iter()
            .any(|e| e.kind == EventKind::SecretsUpdated {}),
        "{events:?}"
    );
    let file = d.file_text();
    assert!(!file.contains(FAKE), "{file}");
    d.holds_no_value(&[]);
}

#[tokio::test]
async fn a_client_sets_checks_and_removes_an_agent_variable() {
    let mut d = Daemon::start(&[("A1_CLIENT_AGENT_VAR", "agent-5ecret")]).await;
    let client = d.client.clone();

    let v = client
        .set_agent_variable("NPM_TOKEN", &env("A1_CLIENT_AGENT_VAR"))
        .await
        .unwrap();
    d.keep(&v);
    assert_eq!(
        (v.name.as_str(), &v.origin, v.state, v.message.as_deref()),
        (
            "NPM_TOKEN",
            &SecretOrigin::Env {
                name: "A1_CLIENT_AGENT_VAR".into()
            },
            SecretState::Ok,
            None
        )
    );
    assert!(v.checked_at.is_some(), "{v:?}");
    let written =
        format!("{HEADER}\n\n[agent_env]\nNPM_TOKEN = {{ env = \"A1_CLIENT_AGENT_VAR\" }}\n");
    assert_eq!(d.file_text(), written);

    // The agent's environment only, never everything: see the file's doc.
    let o = client.check_agent_env().await.unwrap();
    d.keep(&o);
    let found: Vec<_> = o
        .agent_env
        .iter()
        .map(|v| (v.name.as_str(), v.state))
        .collect();
    assert_eq!(found, [("NPM_TOKEN", SecretState::Ok)]);
    assert_eq!(
        token(&o).state,
        SecretState::Unchecked,
        "no plugin's secret"
    );

    // Each refusal has its code and sentence, and writes nothing.
    for (name, pointer, code, message) in [
        ("PATH", env("X"), "invalid_variable", RESERVED),
        ("NPM-TOKEN", env("X"), "invalid_variable", BAD_NAME),
        ("NPM_TOKEN", env("1X"), "invalid_pointer", BAD_NAME),
        (
            "NPM_TOKEN",
            provider("fake-vault", "team/x"),
            "unknown_provider",
            NO_PROVIDER,
        ),
    ] {
        let err = client.set_agent_variable(name, &pointer).await.unwrap_err();
        d.keep(&err);
        assert_api(&err, 400, code, message);
    }
    assert_eq!(d.file_text(), written, "a refusal writes nothing");

    client.remove_agent_variable("NPM_TOKEN").await.unwrap();
    // Its last variable gone, the table goes; the comment line stays.
    assert_eq!(d.file_text(), format!("{HEADER}\n\n"));
    let err = client.remove_agent_variable("NPM_TOKEN").await.unwrap_err();
    d.keep(&err);
    assert_api(&err, 404, "variable_not_found", NO_VARIABLE);

    // A name names no other route: unencoded, `a/b`, `a?b` and `a#b` would,
    // and `a%b` would be read as another name. Each reaches the route and
    // gets its refusal; one a URL cannot carry is not found here.
    for odd in ["a/b", "a%b", "a?b", "a#b"] {
        let err = client
            .set_agent_variable(odd, &env("A1_CLIENT_AGENT_VAR"))
            .await
            .unwrap_err();
        d.keep(&err);
        assert_api(&err, 400, "invalid_variable", BAD_NAME);
        let err = client.remove_agent_variable(odd).await.unwrap_err();
        d.keep(&err);
        assert_api(&err, 404, "variable_not_found", NO_VARIABLE);
    }
    for odd in ["..", ".", ""] {
        let err = client.remove_agent_variable(odd).await.unwrap_err();
        assert!(
            matches!(&err, ClientError::InvalidPathSegment),
            "{odd:?}: {err:?}"
        );
        let err = client
            .set_agent_variable(odd, &env("A1_CLIENT_AGENT_VAR"))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ClientError::InvalidPathSegment),
            "{odd:?}: {err:?}"
        );
    }
    assert_eq!(d.file_text(), format!("{HEADER}\n\n"));
    let o = d.overview().await;
    assert!(o.agent_env.is_empty(), "{:?}", o.agent_env);
    d.holds_no_value(&[]);
}

#[tokio::test]
async fn no_value_reaches_the_daemon_s_log_an_answer_or_an_event() {
    let mut d = Daemon::start(&[("A1_CLIENT_LEAK_VAR", "variable-5ecret")]).await;
    let client = d.client.clone();
    let prints = shell_script(&d.bin.join("prints-a-value"), "echo printed-5ecret");
    let fails = shell_script(
        &d.bin.join("fails-loudly"),
        "echo stdout-5ecret\necho stderr-5ecret >&2\nexit 3",
    );

    // A token pasted where a variable's name belongs, then where a
    // provider's id and its reference belong: the overview names them to
    // the owner's app, as written; the log says only that the entry gave
    // nothing (see `holds_no_value`).
    d.write_file(&format!(
        "[fixture-wasm]\ntoken = {{ env = \"{PASTED_NAME}\" }}\n"
    ));
    let o = d.check().await;
    assert_eq!(
        token(&o).origin,
        SecretOrigin::Env {
            name: PASTED_NAME.into()
        }
    );
    let not_set = format!("the variable {PASTED_NAME} is not set");
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Empty, Some(not_set.as_str()))
    );
    d.write_file(&format!(
        "[fixture-wasm]\ntoken = {{ provider = \"{PASTED_PROVIDER}\", reference = \"{PASTED_REFERENCE}\" }}\n"
    ));
    let o = d.check().await;
    assert_eq!(
        token(&o).origin,
        SecretOrigin::Provider {
            provider: PASTED_PROVIDER.into(),
            reference: PASTED_REFERENCE.into()
        }
    );
    let no_provider = format!("no plugin named {PASTED_PROVIDER} provides secrets");
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Unavailable, Some(no_provider.as_str()))
    );

    // A command pointer with a pasted value for an argument: the argument is
    // counted, and what the command prints is the value.
    d.write_file(&format!(
        "[fixture-wasm]\ntoken = {{ command = [{}, \"--token\", \"argument-5ecret\"] }}\n",
        toml_string(&prints)
    ));
    let o = d.overview().await;
    assert_eq!(
        (&token(&o).origin, token(&o).state),
        (
            &SecretOrigin::Command {
                program: prints.display().to_string(),
                args: 2
            },
            SecretState::Unchecked
        )
    );
    let o = d.check().await;
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Ok, None)
    );

    // A command that fails, printing a value on stdout and on stderr: its
    // sentence names its exit status only, in a check and in the plugin's
    // `needs_auth` once a run of it needs the secret.
    d.write_file(&format!(
        "[fixture-wasm]\ntoken = {{ command = [{}, \"argument-5ecret\"] }}\n",
        toml_string(&fails)
    ));
    let failed = "its command failed (exit status 3)";
    let o = d.check().await;
    assert_eq!(
        token(&o).origin,
        SecretOrigin::Command {
            program: fails.display().to_string(),
            args: 1
        }
    );
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Failed, Some(failed))
    );
    let enabled = client.set_plugin_enabled(FIXTURE, true).await.unwrap();
    d.keep(&enabled);
    let held = d
        .plugin_until("needs_auth", |s| {
            matches!(s.state, PluginState::NeedsAuth { .. })
        })
        .await;
    assert_eq!(
        held.state,
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: format!("token: {failed}")
        }
    );

    // Values pasted into the wrong fields of a request: each refusal is a
    // fixed sentence, and nothing is written.
    let before = d.file_text();
    let refusals = [
        (
            FIXTURE,
            "token",
            env("field-5ecret"),
            400,
            "invalid_pointer",
            BAD_NAME,
        ),
        (
            FIXTURE,
            "token",
            provider("field-5ecret", "team/x"),
            400,
            "unknown_provider",
            NO_PROVIDER,
        ),
        (
            FIXTURE,
            "token",
            provider("fake-vault", "field-5ecret"),
            400,
            "unknown_provider",
            NO_PROVIDER,
        ),
        (
            FIXTURE,
            "token",
            provider("Field_5ecret", "team/x"),
            400,
            "invalid_pointer",
            BAD_PROVIDER,
        ),
        (
            FIXTURE,
            "token",
            provider("fake-vault", "-field-5ecret"),
            400,
            "invalid_pointer",
            BAD_REFERENCE,
        ),
        (
            "field-5ecret",
            "token",
            env("A1_CLIENT_LEAK_VAR"),
            404,
            "plugin_not_found",
            "no such plugin",
        ),
        (
            FIXTURE,
            "field-5ecret",
            env("A1_CLIENT_LEAK_VAR"),
            404,
            "secret_not_declared",
            NOT_DECLARED,
        ),
    ];
    for (plugin, key, pointer, status, code, message) in refusals {
        let err = client
            .set_plugin_secret(plugin, key, &pointer)
            .await
            .unwrap_err();
        d.keep(&err);
        assert_api(&err, status, code, message);
    }
    for (plugin, key, code, message) in [
        (
            "field-5ecret",
            "token",
            "plugin_not_found",
            "no such plugin",
        ),
        (FIXTURE, "field-5ecret", "secret_not_declared", NOT_DECLARED),
    ] {
        let err = client.remove_plugin_secret(plugin, key).await.unwrap_err();
        d.keep(&err);
        assert_api(&err, 404, code, message);
    }
    let err = client
        .check_secrets(Some("field-5ecret"))
        .await
        .unwrap_err();
    d.keep(&err);
    assert_api(&err, 404, "plugin_not_found", "no such plugin");
    // Bodies the typed client cannot send.
    let put = "/v1/secrets/plugins/fixture-wasm/token";
    for body in [
        r#"{"kind": "env", "name": "A1_CLIENT_LEAK_VAR", "value": "field-5ecret"}"#,
        r#"{"kind": "field-5ecret"}"#,
        r#"["env", "field-5ecret"]"#,
        r#""field-5ecret""#,
        "field-5ecret",
    ] {
        let answer = d.raw(Method::PUT, put, body).await;
        let refused = json!({"error": "bad_request", "message": POINTER_BODY});
        assert_eq!(answer, (400, refused), "{body}");
    }
    let body = r#"{"kind": "command", "command": ["/bin/echo", "field-5ecret"]}"#;
    let answer = d.raw(Method::PUT, put, body).await;
    let refused = json!({"error": "invalid_pointer", "message": BY_HAND});
    assert_eq!(answer, (400, refused));
    for body in [
        r#"{"plugin_id": "fixture-wasm", "value": "field-5ecret"}"#,
        r#"{"plugin_id": ["field-5ecret"]}"#,
        "field-5ecret",
    ] {
        let answer = d.raw(Method::POST, "/v1/secrets/check", body).await;
        let refused = json!({"error": "bad_request", "message": CHECK_BODY});
        assert_eq!(answer, (400, refused), "{body}");
    }
    assert_eq!(d.file_text(), before, "a refusal writes nothing");

    // A value pasted where a pointer belongs: the file cannot be used, and
    // nothing resolves until it is fixed, not even in a run of the plugin.
    // Its sentence names the table and the key, or the line.
    d.write_file("[fixture-wasm]\ntoken = \"pasted-5ecret\"\n");
    let shape = "secrets.toml cannot be used: fixture-wasm.token must be { env = ... }, \
                 { command = [...] } or { provider = ..., reference = ... }";
    let o = d.overview().await;
    assert_eq!(
        (o.file.state, o.file.message.as_deref()),
        (FileState::Unusable, Some(shape))
    );
    // Shown as if the file had no entries, and not found since it changed.
    assert_eq!(
        (&token(&o).origin, token(&o).state),
        (&SecretOrigin::None, SecretState::Unchecked)
    );
    let o = d.check().await;
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Failed, Some(shape))
    );
    let set = client
        .set_plugin_secret(FIXTURE, "token", &env("A1_CLIENT_LEAK_VAR"))
        .await
        .unwrap_err();
    let removed = client
        .remove_plugin_secret(FIXTURE, "token")
        .await
        .unwrap_err();
    for err in [set, removed] {
        d.keep(&err);
        assert_api(&err, 409, "secrets_file_unusable", shape);
    }
    // A token pasted as a key, then as a table, then as a key of
    // `[agent_env]` (a variable's name each, after a reserved prefix or with
    // a `-`): the sentence names it, as the owner wrote it; the log gives the
    // reason's class only (see `holds_no_value`).
    for (text, reason) in [
        (
            format!("[fixture-wasm]\n{PASTED_NAME} = \"x\"\n"),
            format!(
                "fixture-wasm.{PASTED_NAME} must be {{ env = ... }}, {{ command = [...] }} \
                 or {{ provider = ..., reference = ... }}"
            ),
        ),
        (
            format!("[{PASTED_NAME}]\ntoken = \"x\"\n"),
            format!("[{PASTED_NAME}] is not a plugin id"),
        ),
        (
            format!("[agent_env]\nLD_{PASTED_NAME} = {{ env = \"X\" }}\n"),
            format!(
                "agent_env.LD_{PASTED_NAME}: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, \
                 PATH and HOME)"
            ),
        ),
        (
            format!("[agent_env]\n{PASTED_PROVIDER} = {{ env = \"X\" }}\n"),
            format!(
                "agent_env.{PASTED_PROVIDER}: this name is not a variable's name (a letter or _, \
                 then up to 127 letters, digits or _)"
            ),
        ),
    ] {
        d.write_file(&text);
        let sentence = format!("secrets.toml cannot be used: {reason}");
        let o = d.check().await;
        assert_eq!(o.file.message.as_deref(), Some(sentence.as_str()));
        assert_eq!(
            (token(&o).state, token(&o).message.as_deref()),
            (SecretState::Failed, Some(sentence.as_str()))
        );
    }
    d.write_file("[fixture-wasm]\ntoken = pasted-5ecret\n");
    let not_toml = "secrets.toml cannot be used: it is not valid TOML (line 2)";
    let o = d.check().await;
    assert_eq!(o.file.message.as_deref(), Some(not_toml));
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Failed, Some(not_toml))
    );
    client.sync_plugin_resource(FIXTURE, "items").await.unwrap();
    let expected = PluginState::NeedsAuth {
        missing: vec!["token".into()],
        message: format!("token: {not_toml}"),
    };
    d.plugin_until("the file's sentence", |s| s.state == expected)
        .await;

    // Fixed by hand, the file is used at once, and the app's edit keeps the
    // owner's comment. The plugin, held since the file's sentence, comes
    // back at a check alone: the daemon has connected its secrets service
    // to its plugin manager, or a check would renew nothing.
    d.write_file(&format!("{HEADER}\n\n# The owner's note.\n"));
    let status = client
        .set_plugin_secret(FIXTURE, "token", &env("A1_CLIENT_LEAK_VAR"))
        .await
        .unwrap();
    d.keep(&status);
    assert_eq!(
        (status.state, status.message.as_deref()),
        (SecretState::Ok, None)
    );
    assert_eq!(
        d.file_text(),
        format!(
            "{HEADER}\n\n# The owner's note.\n\n[fixture-wasm]\ntoken = {{ env = \"A1_CLIENT_LEAK_VAR\" }}\n"
        )
    );
    let o = d.check().await;
    assert_eq!(
        (token(&o).state, token(&o).message.as_deref()),
        (SecretState::Ok, None)
    );
    d.plugin_until("six items after a check", |s| {
        s.state == PluginState::Ready && s.resources[0].item_count == 6
    })
    .await;
    let status = client.remove_plugin_secret(FIXTURE, "token").await.unwrap();
    d.keep(&status);
    assert_eq!(status.state, SecretState::NotSet);
    let o = d.overview().await;
    assert_eq!(o.file.state, FileState::Ok);

    // A token pasted where a variable's name belongs, through the agent
    // variable calls: a name by the rule, set (to the daemon's variable,
    // then to one that is not set, whose failure is logged), checked and
    // removed; then in names the daemon refuses. The answers name it to the
    // owner's app; the log holds neither it nor the path of any of these
    // requests (see `holds_no_value`).
    for (pointer, state) in [
        ("A1_CLIENT_LEAK_VAR", SecretState::Ok),
        (PASTED_NAME, SecretState::Empty),
    ] {
        let v = client
            .set_agent_variable(PASTED_NAME, &env(pointer))
            .await
            .unwrap();
        d.keep(&v);
        assert_eq!((v.name.as_str(), v.state), (PASTED_NAME, state));
    }
    let o = client.check_agent_env().await.unwrap();
    d.keep(&o);
    let not_set = format!("the variable {PASTED_NAME} is not set");
    assert_eq!(o.agent_env[0].message.as_deref(), Some(not_set.as_str()));
    client.remove_agent_variable(PASTED_NAME).await.unwrap();
    let err = client.remove_agent_variable(PASTED_NAME).await.unwrap_err();
    d.keep(&err);
    assert_api(&err, 404, "variable_not_found", NO_VARIABLE);
    for (name, message) in [
        (format!("LD_{PASTED_NAME}"), RESERVED),
        (PASTED_PROVIDER.to_owned(), BAD_NAME),
        (format!("{PASTED_NAME}/{PASTED_PROVIDER}"), BAD_NAME),
    ] {
        let err = client
            .set_agent_variable(&name, &env("A1_CLIENT_LEAK_VAR"))
            .await
            .unwrap_err();
        d.keep(&err);
        assert_api(&err, 400, "invalid_variable", message);
        let err = client.remove_agent_variable(&name).await.unwrap_err();
        d.keep(&err);
        assert_api(&err, 404, "variable_not_found", NO_VARIABLE);
    }
    assert!(!d.file_text().contains("agent_env"), "{}", d.file_text());

    let events = d.events().await;
    for kind in ["secrets_updated", "plugin_updated"] {
        assert!(
            events.iter().any(|e| e.kind.type_name() == kind),
            "no {kind}: {events:?}"
        );
    }
    d.holds_no_value(&[
        "a secret did not resolve: its entry's variable is not set",
        "a secret did not resolve: its entry's provider does not provide secrets",
        "a secret did not resolve: its command failed (exit status 3)",
        "a secret did not resolve: secrets.toml cannot be used: an entry has the wrong shape",
        "a secret did not resolve: secrets.toml cannot be used: a table is not a plugin id",
        "a secret did not resolve: secrets.toml cannot be used: an agent variable's name is reserved",
        "a secret did not resolve: secrets.toml cannot be used: an agent variable's name is not valid",
        "a secret did not resolve: secrets.toml cannot be used: it is not valid TOML (line 2)",
        "a variable of the agent's environment did not resolve: its entry's variable is not set",
    ]);
}
