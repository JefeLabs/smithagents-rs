//! A secret that points at a provider: the made-up vault `fake-vault`
//! resolving a reference with its command, the state and sentence of each of
//! its answers, what keeps it from answering, a provider's own secret, and
//! how often its command runs.
//!
//! The vault is the script `tests/bin/fake-vault`, copied into each test's
//! own `bin`, the only place the service's and the manager's `CommandFinder`
//! look: no real vault, password manager or other installed program is ever
//! run. Every vault a test starts ends by itself or by its own time limit,
//! which kills its process group. A variable a test sets has a name no other
//! test uses. Every made-up value holds `5ecret`.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use smithagents_core::event::EventKind;
use smithagents_core::plugin::PluginState;
use smithagents_core::secrets::{
    PointerInput, ProviderInfo, SecretOrigin, SecretState, SecretStatus, SecretsOverview,
};
use smithagents_plugin_host::{CallError, CallHandle, PluginRuntime, SecretSource};
use smithagents_plugin_protocol::{
    HostMode, Manifest, PluginError, PluginId, SyncPage, SyncRequest,
};
use smithagents_server::events::EventBus;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::secrets::{AgentEnvSource, CheckScope, SecretsError, SecretsService};
use smithagents_server::store::{PluginConfig, Store};
use tempfile::TempDir;

use common::vault::{vault_plugin, vault_plugin_of, FakeVault, VAULT_MANIFEST};
use SecretState::{Empty, Failed, SignedOut, Unavailable};

/// The vault's own secret, from a command pointer written by hand.
const CONFIG: &str = "[fake-vault]\nconfig = { command = [\"sh\", \"-c\", \"echo cfg-5ecret\"] }\n";
/// A pointer at the vault's `team/jira-token`.
const TEAM_JIRA: &str = "{ provider = \"fake-vault\", reference = \"team/jira-token\" }";
/// `jira-plug`'s token, from the vault.
const JIRA: &str =
    "[jira-plug]\ntoken = { provider = \"fake-vault\", reference = \"team/jira-token\" }\n";

const TURNED_OFF: &str = "Fake Vault is turned off";
const NOT_INSTALLED: &str = "Fake Vault needs Fake Vault CLI (fake-vault): not installed";
const OWN_SECRET: &str = "a provider's own secret cannot point at a provider";

fn id(text: &str) -> PluginId {
    text.parse().unwrap()
}

/// A runtime that counts its calls and answers each with an empty last page,
/// or, once it `refuses`, as a service that refused the credentials it was
/// given.
#[derive(Default)]
struct Counting {
    calls: AtomicUsize,
    refuses: AtomicBool,
}

impl Counting {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl PluginRuntime for Counting {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.refuses.load(Ordering::SeqCst) {
            return Err(CallError::Plugin(PluginError::Auth {
                message: "the service refused the token".into(),
            }));
        }
        Ok(SyncPage::new(vec![]).with_done(true))
    }
}

/// A built-in plugin with one resource and one secret, `token`, which the
/// tests point at the vault.
fn consumer(id: &str, runtime: &Arc<Counting>) -> LoadedPlugin {
    consumer_of(id, &["token"], runtime)
}

/// A built-in plugin with one resource and the secrets `keys`.
fn consumer_of(id: &str, keys: &[&str], runtime: &Arc<Counting>) -> LoadedPlugin {
    let secrets: String = keys
        .iter()
        .map(|key| format!("[[secrets]]\nkey = \"{key}\"\nlabel = \"Secret {key}\"\n"))
        .collect();
    let manifest = Manifest::parse(&format!(
        "id = \"{id}\"\nname = \"Plugin {id}\"\nversion = \"1.0.0\"\ncontract = 1\n\
         host = \"in-process\"\nhosts = [\"api.example.com\"]\n{secrets}\
         [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n"
    ))
    .unwrap();
    LoadedPlugin {
        manifest,
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::Code(runtime.clone())),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// What a fixture is made of, beside `other-plug` and `installed-vault` (an
/// installed plugin that declares the secrets role, which is held and never
/// a provider).
struct Setup {
    /// The vault's manifest.
    vault: String,
    /// The id of the first plugin that points at the vault, `jira-plug`
    /// unless the test looks for its own lines in the log, which this whole
    /// binary shares: it then gives an id no other test uses.
    consumer: &'static str,
    /// A second built-in provider, `spare-vault`, with the same command.
    spare: bool,
    /// A third plugin, `pair-plug`, which declares two secrets: `token` and
    /// `zone`.
    pair: bool,
    /// Whether the service is connected to the manager.
    connect: bool,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            vault: VAULT_MANIFEST.to_owned(),
            consumer: "jira-plug",
            spare: false,
            pair: false,
            connect: true,
        }
    }
}

/// A scratch home with its `secrets.toml`, the fake vault in a scratch `bin`
/// (which the service's and the manager's finder search alone), the service,
/// and the manager started with it as its source. The two plugins that
/// point at the vault start disabled, so that no run of theirs resolves a
/// secret at a time of its own: every run of the vault is one a test asked
/// for.
struct Fx {
    dir: TempDir,
    home: PathBuf,
    vault: FakeVault,
    bus: EventBus,
    svc: SecretsService,
    m: PluginManager,
    /// The runtimes of the setup's first plugin (`jira-plug` by default),
    /// `other-plug` and `pair-plug` (loaded only when the setup asks).
    jira: Arc<Counting>,
    other: Arc<Counting>,
    pair: Arc<Counting>,
}

impl Fx {
    async fn new(file: &str) -> Fx {
        Fx::start(file, Setup::default()).await
    }

    async fn start(file: &str, setup: Setup) -> Fx {
        logs();
        let dir = TempDir::new().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let vault = FakeVault::new(dir.path());
        let (jira, other, pair) = (
            Arc::<Counting>::default(),
            Arc::<Counting>::default(),
            Arc::<Counting>::default(),
        );
        let plugins = || {
            let mut plugins = vec![
                vault_plugin_of(&setup.vault, Origin::Builtin),
                consumer(setup.consumer, &jira),
                consumer("other-plug", &other),
                vault_plugin_of(
                    &VAULT_MANIFEST.replace("id = \"fake-vault\"", "id = \"installed-vault\""),
                    Origin::Installed,
                ),
            ];
            if setup.spare {
                plugins.push(vault_plugin_of(
                    &VAULT_MANIFEST
                        .replace("id = \"fake-vault\"", "id = \"spare-vault\"")
                        .replace("name = \"Fake Vault\"", "name = \"Spare Vault\""),
                    Origin::Builtin,
                ));
            }
            if setup.pair {
                plugins.push(consumer_of("pair-plug", &["token", "zone"], &pair));
            }
            plugins
        };
        let bus = EventBus::new(4096);
        let store = Store::open_in_memory().await.unwrap();
        let pair_plug = setup.pair.then_some("pair-plug");
        for consumer in [setup.consumer, "other-plug"].into_iter().chain(pair_plug) {
            store
                .set_plugin_config(
                    consumer,
                    &PluginConfig {
                        enabled: false,
                        settings: json!({}),
                    },
                )
                .await
                .unwrap();
        }
        let cfg = ManagerConfig {
            commands: vault.finder(),
            ..ManagerConfig::default()
        };
        let (m, svc) = if setup.connect {
            let paths = Paths { home: home.clone() };
            let finder = vault.finder();
            let bus_for_secrets = bus.clone();
            PluginManager::start_with_secrets(store, bus.clone(), plugins(), cfg, |view, loaded| {
                let svc = SecretsService::new(&paths, loaded, finder, bus_for_secrets, Some(view));
                (Arc::new(svc.clone()), svc)
            })
            .await
            .unwrap()
        } else {
            let svc = SecretsService::new(
                &Paths { home: home.clone() },
                &plugins(),
                vault.finder(),
                bus.clone(),
                None,
            );
            let m = PluginManager::start(store, bus.clone(), Arc::new(svc.clone()), plugins(), cfg)
                .await
                .unwrap();
            (m, svc)
        };
        let fx = Fx {
            dir,
            home,
            vault,
            bus,
            svc,
            m,
            jira,
            other,
            pair,
        };
        fx.write(file);
        fx
    }

    fn file(&self) -> PathBuf {
        self.home.join("secrets.toml")
    }

    /// Replaces `secrets.toml` with `text`, mode 0600, as an editor that
    /// saves to a new file and renames it does.
    fn write(&self, text: &str) {
        let new = self.home.join("secrets.toml.new");
        fs::write(&new, text).unwrap();
        fs::set_permissions(&new, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&new, self.file()).unwrap();
    }

    fn read(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }

    /// A check of `plugin` (`{"plugin_id": plugin}`): what it found of `key`.
    async fn check_one(&self, plugin: &str, key: &str) -> SecretStatus {
        let o = self
            .svc
            .check(CheckScope::Plugin(plugin.into()))
            .await
            .unwrap();
        secret(&o, plugin, key).clone()
    }

    /// Every event the bus carried, as the WebSocket would send them.
    fn events(&self) -> String {
        let backlog = self.bus.subscribe(Some(0)).unwrap().backlog;
        serde_json::to_string(&backlog).unwrap()
    }

    /// How many `plugin_updated` events the bus carried for `plugin`: a
    /// renewal publishes one, even for a plugin whose run then finds a
    /// secret missing again and calls nothing.
    fn updates_of(&self, plugin: &str) -> usize {
        let backlog = self.bus.subscribe(Some(0)).unwrap().backlog;
        backlog
            .iter()
            .filter(|e| matches!(&e.kind, EventKind::PluginUpdated(status) if status.id == plugin))
            .count()
    }

    /// What the manager says `plugin` is.
    async fn state(&self, plugin: &str) -> PluginState {
        self.m.get(plugin).await.expect("plugin listed").state
    }

    /// Enables each of `plugins` and runs what is due, one plugin at a time.
    /// Enabling a plugin forgets what its entries answered, a reference it
    /// shares included, so each one's first run asks the vault once, after
    /// the run before it has ended.
    async fn enable_one_by_one(&self, plugins: &[&str]) {
        for plugin in plugins {
            self.m.set_enabled(plugin, true).await.unwrap();
            self.m.run_due().await;
        }
    }
}

async fn value(fx: &Fx, plugin: &str, key: &str) -> Option<String> {
    fx.svc
        .resolve(&id(plugin), key)
        .await
        .ok()
        .map(|secret| secret.expose().to_string())
}

fn secret<'a>(o: &'a SecretsOverview, plugin: &str, key: &str) -> &'a SecretStatus {
    o.plugins
        .iter()
        .find(|p| p.plugin_id == plugin)
        .and_then(|p| p.secrets.iter().find(|s| s.key == key))
        .unwrap_or_else(|| panic!("{plugin}.{key} is in the overview"))
}

fn provider_in(provider: &str, reference: &str) -> PointerInput {
    PointerInput::Provider {
        provider: provider.into(),
        reference: reference.into(),
    }
}

/// The vault as the overview lists it.
fn vault_info(usable: bool, message: Option<&str>) -> ProviderInfo {
    ProviderInfo {
        plugin_id: "fake-vault".into(),
        name: "Fake Vault".into(),
        usable,
        message: message.map(Into::into),
        reference_label: "Path".into(),
        reference_example: Some("team/github-token".into()),
    }
}

/// `CONFIG`'s table with `config` pointing at `config`, then `rest`.
fn with_config(config: &str, rest: &str) -> String {
    format!("[fake-vault]\nconfig = {config}\n{rest}")
}

/// `plugin`'s table, its `token` pointing at `pointer`.
fn token(plugin: &str, pointer: &str) -> String {
    format!("[{plugin}]\ntoken = {pointer}\n")
}

/// A fixture whose first plugin pointing at the vault is `consumer`, which
/// no other test uses, its token at `team/jira-token`.
async fn fixture_for(consumer: &'static str, setup: Setup) -> Fx {
    Fx::start(
        &format!("{CONFIG}{}", token(consumer, TEAM_JIRA)),
        Setup { consumer, ..setup },
    )
    .await
}

/// Writes an executable shell script at `path`.
fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// How many lines the file holds: one per run of the script that writes it.
fn count(path: &Path) -> usize {
    fs::read_to_string(path).map_or(0, |text| text.lines().count())
}

/// Whether `state` is `needs_auth` because a secret did not resolve (its
/// `missing` names a key), not because the plugin's service refused it.
fn held_for_a_secret(state: &PluginState) -> bool {
    matches!(state, PluginState::NeedsAuth { missing, .. } if !missing.is_empty())
}

/// Captured log output.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Everything this test binary logs, from every test and every thread, at
/// every level. Global on purpose, as in `secrets.rs`: every fixture asks for
/// it before it starts anything.
fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

/// Whether the log has the service's line for a failed resolution of
/// `plugin`'s `key` in `state`, saying exactly `sentence` (not a longer
/// sentence that starts with it).
fn logged(plugin: &str, key: &str, state: &str, sentence: &str) -> bool {
    let fields = format!("plugin={plugin} key={key} state={state}");
    let said = format!("a secret did not resolve: {sentence}");
    logs().text().lines().any(|line| {
        line.contains(&fields)
            && line.match_indices(&said).any(|(at, _)| {
                let rest = &line[at + said.len()..];
                rest.is_empty() || rest.starts_with(" plugin=")
            })
    })
}

/// Whether the process `pid` runs (a zombie does not).
fn alive(pid: &str) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid.trim()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// The first line of `path` once it holds a whole one, waiting for at most
/// 20 s on the real clock (a bound for a busy machine); none after that.
/// Blocks its thread.
fn line_of(path: &Path) -> Option<String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let text = fs::read_to_string(path).unwrap_or_default();
        if let Some((line, _)) = text.split_once('\n') {
            return Some(line.to_owned());
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits, for at most 10 s on the real clock, until `pid` no longer runs.
fn until_gone(pid: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while alive(pid) {
        assert!(std::time::Instant::now() < deadline, "left running: {pid}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Kills the vault's `hang` process, when a test fails while it still
/// sleeps: its pid from `hang.pid`, and only while that process is the
/// vault's `sleep 600`.
struct StopTheHang<'a>(&'a FakeVault);

impl Drop for StopTheHang<'_> {
    fn drop(&mut self) {
        let pid = self.0.read("hang.pid");
        let pid = pid.trim();
        if !std::thread::panicking() || pid.is_empty() || !alive(pid) {
            return;
        }
        let out = std::process::Command::new("ps")
            .args(["-o", "command=", "-p", pid])
            .output()
            .unwrap();
        if String::from_utf8_lossy(&out.stdout).contains("sleep 600") {
            if let Some(pid) = pid
                .parse::<i32>()
                .ok()
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
    }
}

#[tokio::test]
async fn a_reference_is_resolved_by_the_provider_s_command() {
    let fx = Fx::new(&format!("{CONFIG}{JIRA}")).await;
    fx.vault.set("value", "vault-5ecret\n");
    assert_eq!(
        value(&fx, "jira-plug", "token").await.as_deref(),
        Some("vault-5ecret")
    );
    assert_eq!(fx.vault.calls(), ["get team/jira-token"]);
    // The vault's own secret reaches it as its variable. (That no daemon
    // variable does is shown in `secrets_api.rs`'s leak proof, which sets
    // one while the vault runs.)
    let env = fx.vault.env_log();
    assert!(
        env.lines().any(|l| l == "FAKE_VAULT_CONFIG=cfg-5ecret"),
        "the vault was not given its own secret"
    );
    assert_eq!(
        fx.vault.cwd_log().trim(),
        fs::canonicalize(&fx.home).unwrap().to_str().unwrap(),
        "run in the daemon's home"
    );

    // Remembered: a second resolution does not run it again.
    assert_eq!(
        value(&fx, "jira-plug", "token").await.as_deref(),
        Some("vault-5ecret")
    );
    assert_eq!(fx.vault.calls().len(), 1);

    let o = fx.svc.overview().await;
    let token = secret(&o, "jira-plug", "token");
    assert_eq!(
        token.origin,
        SecretOrigin::Provider {
            provider: "fake-vault".into(),
            reference: "team/jira-token".into()
        }
    );
    assert_eq!(
        (token.state, token.message.as_deref()),
        (SecretState::Ok, None)
    );
    assert_eq!(
        secret(&o, "fake-vault", "config").state,
        SecretState::Ok,
        "the vault's own secret was resolved as any is"
    );
    assert_eq!(o.providers, [vault_info(true, None)]);
}

// A variable of `[agent_env]` may point at a provider: it is no provider's
// own secret.
#[tokio::test]
async fn an_agent_variable_is_resolved_by_the_provider_s_command() {
    let fx = Fx::new(&format!("{CONFIG}[agent_env]\nGH_TOKEN = {TEAM_JIRA}\n")).await;
    fx.vault.set("value", "vault-5ecret\n");
    let env = fx.svc.agent_env().await.unwrap();
    assert_eq!(
        env.get("GH_TOKEN").map(|value| value.expose()),
        Some("vault-5ecret")
    );
    assert_eq!(fx.vault.calls(), ["get team/jira-token"]);

    let v = fx
        .svc
        .set_variable("NPM_TOKEN", &provider_in("fake-vault", "team/npm-token"))
        .await
        .unwrap();
    assert_eq!(
        (v.state, v.origin),
        (
            SecretState::Ok,
            SecretOrigin::Provider {
                provider: "fake-vault".into(),
                reference: "team/npm-token".into()
            }
        )
    );
    assert_eq!(fx.vault.calls()[1..], ["get team/npm-token"]);
    // A provider must be a loaded built-in plugin that provides secrets.
    let before = fx.read();
    for provider in ["no-vault", "installed-vault"] {
        assert!(
            matches!(
                fx.svc
                    .set_variable("NPM_TOKEN", &provider_in(provider, "team/x"))
                    .await,
                Err(SecretsError::UnknownProvider)
            ),
            "{provider}"
        );
    }
    assert_eq!(fx.read(), before);

    // Turned off: each variable says so, by name.
    fx.m.set_enabled("fake-vault", false).await.unwrap();
    assert_eq!(
        fx.svc.agent_env().await.unwrap_err(),
        format!(
            "the agent's environment could not be put together: GH_TOKEN ({TURNED_OFF}); \
             NPM_TOKEN ({TURNED_OFF}). See Settings, Secrets."
        )
    );
    let o = fx.svc.check(CheckScope::AgentEnv).await.unwrap();
    let states: Vec<_> = o
        .agent_env
        .iter()
        .map(|v| (v.name.as_str(), v.state))
        .collect();
    assert_eq!(
        states,
        [("GH_TOKEN", Unavailable), ("NPM_TOKEN", Unavailable)]
    );
    assert_eq!(
        fx.vault.calls().len(),
        2,
        "a provider turned off runs nothing"
    );
}

// Two variables pointing at one reference: the vault runs once for both, in
// the agent's environment and in a check of it.
#[tokio::test]
async fn two_variables_with_one_reference_run_the_vault_once() {
    let fx = Fx::new(&format!(
        "{CONFIG}[agent_env]\nGH_TOKEN = {TEAM_JIRA}\nJIRA_TOKEN = {TEAM_JIRA}\n"
    ))
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    let env = fx.svc.agent_env().await.unwrap();
    let values: Vec<_> = env
        .names()
        .map(|name| (name, env.get(name).map(|value| value.expose())))
        .collect();
    assert_eq!(
        values,
        [
            ("GH_TOKEN", Some("vault-5ecret")),
            ("JIRA_TOKEN", Some("vault-5ecret"))
        ]
    );
    assert_eq!(fx.vault.calls(), ["get team/jira-token"]);
    let o = fx.svc.check(CheckScope::AgentEnv).await.unwrap();
    assert!(
        o.agent_env.iter().all(|v| v.state == SecretState::Ok),
        "{:?}",
        o.agent_env
    );
    assert_eq!(
        fx.vault.calls(),
        ["get team/jira-token", "get team/jira-token"]
    );
}

#[tokio::test]
async fn each_answer_of_the_provider_has_its_state_and_sentence() {
    let me = "answers-plug";
    let fx = fixture_for(me, Setup::default()).await;
    let cases = [
        (
            "not-found",
            Empty,
            "Fake Vault has nothing at its reference",
            "its entry's provider has nothing at its reference",
        ),
        (
            "signed-out",
            SignedOut,
            "Fake Vault is not signed in",
            "its entry's provider is not signed in",
        ),
        (
            "fail",
            Failed,
            "Fake Vault failed (exit status 1)",
            "its entry's provider failed",
        ),
        (
            "killed",
            Failed,
            "Fake Vault failed (no exit status)",
            "its entry's provider failed (no exit status)",
        ),
        (
            "two-lines",
            Failed,
            "Fake Vault printed more than one line",
            "its entry's provider printed more than one line",
        ),
        (
            "too-much",
            Failed,
            "Fake Vault printed more than one line",
            "its entry's provider printed more than one line",
        ),
        (
            "not-text",
            Failed,
            "Fake Vault printed something that is not text",
            "its entry's provider printed something that is not text",
        ),
    ];
    for (control, state, sentence, log) in cases {
        fx.vault.set(control, "");
        let st = fx.check_one(me, "token").await;
        assert_eq!(
            (st.state, st.message.as_deref()),
            (state, Some(sentence)),
            "{control}"
        );
        fx.vault.clear(control);
        assert!(
            logged(me, "token", state.name(), log),
            "{control}: {}",
            logs().text()
        );
    }
    // No value file: it printed nothing.
    let st = fx.check_one(me, "token").await;
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Empty, Some("Fake Vault has nothing at its reference"))
    );
    assert_eq!(fx.vault.calls(), vec!["get team/jira-token"; 8]);

    // Nothing the vault printed reached the overview, an event or the log,
    // and neither did its reference or a sentence made of its name.
    let o = serde_json::to_string(&fx.svc.overview().await).unwrap();
    let log = logs().text();
    for text in [&o, &fx.events(), &log] {
        assert!(!text.contains("LEAK-"), "{text}");
    }
    assert!(!log.contains("team/jira-token"), "{log}");
    for (_, _, sentence, _) in cases {
        assert!(!log.contains(sentence), "{log}");
    }
}

// Review Focus 3.
#[tokio::test]
async fn a_provider_that_hangs_is_stopped_after_its_timeout() {
    let me = "hang-plug";
    let fx = fixture_for(
        me,
        Setup {
            vault: VAULT_MANIFEST.replace("timeout_secs = 10", "timeout_secs = 1"),
            ..Setup::default()
        },
    )
    .await;
    let _stop = StopTheHang(&fx.vault);
    fx.vault.set("hang", "");
    // The vault's 1 s passes on tokio's clock, paused here: it moves only
    // once the vault has written its pid, which the test waits for on a
    // blocking thread (that keeps the clock still while it runs). So the
    // limit passes while the vault sleeps, however slowly it started.
    tokio::time::pause();
    let pid_file = fx.vault.dir.join("hang.pid");
    let (st, pid) = tokio::join!(
        // An upper bound, on the paused clock, should the limit not work.
        tokio::time::timeout(Duration::from_secs(30), fx.check_one(me, "token")),
        async {
            tokio::task::spawn_blocking(move || line_of(&pid_file))
                .await
                .unwrap()
        }
    );
    tokio::time::resume();
    let st = st.expect("the vault's time limit ended its run");
    let pid = pid.expect("the vault ran and wrote its pid");
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Failed, Some("Fake Vault did not answer within 1 s"))
    );
    assert!(logged(
        me,
        "token",
        "failed",
        "its entry's provider did not answer in time"
    ));
    until_gone(&pid);
}

// Review Focus 5.
#[tokio::test]
async fn a_provider_that_cannot_be_reached_says_why() {
    let me = "reach-plug";
    let fx = fixture_for(me, Setup::default()).await;
    fx.vault.set("value", "vault-5ecret\n");

    // Turned off: nothing runs, also when asked again without a check.
    fx.m.set_enabled("fake-vault", false).await.unwrap();
    let st = fx.check_one(me, "token").await;
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Unavailable, Some(TURNED_OFF))
    );
    assert!(logged(
        me,
        "token",
        "unavailable",
        "its entry's provider is turned off"
    ));
    assert_eq!(
        fx.svc.overview().await.providers,
        [vault_info(false, Some(TURNED_OFF))]
    );
    assert_eq!(value(&fx, me, "token").await, None);
    assert!(fx.vault.calls().is_empty());
    // Enabled again: ok at once, without a check.
    fx.m.set_enabled("fake-vault", true).await.unwrap();
    assert_eq!(
        value(&fx, me, "token").await.as_deref(),
        Some("vault-5ecret")
    );
    assert_eq!(fx.vault.calls().len(), 1);
    assert_eq!(fx.svc.overview().await.providers, [vault_info(true, None)]);

    // Its command is not installed.
    fs::remove_file(fx.vault.bin.join("fake-vault")).unwrap();
    assert_eq!(
        fx.svc.overview().await.providers,
        [vault_info(false, Some(NOT_INSTALLED))]
    );
    let st = fx.check_one(me, "token").await;
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Unavailable, Some(NOT_INSTALLED))
    );
    assert!(logged(
        me,
        "token",
        "unavailable",
        "its entry's provider's command is not installed"
    ));
    FakeVault::new(fx.dir.path());

    // Its own secret does not resolve: the overview's provider is usable
    // (it resolves nothing), the reference is not.
    fx.write(&with_config(
        "{ env = \"A1_PROV_UNSET_V1\" }",
        &token(me, TEAM_JIRA),
    ));
    let st = fx.check_one(me, "token").await;
    assert_eq!(
        (st.state, st.message.as_deref()),
        (
            Unavailable,
            Some("Fake Vault is not set up: the variable A1_PROV_UNSET_V1 is not set")
        )
    );
    assert!(logged(
        me,
        "token",
        "unavailable",
        "its entry's provider is not set up"
    ));
    let o = fx.svc.overview().await;
    assert_eq!(o.providers, [vault_info(true, None)]);
    let config = secret(&o, "fake-vault", "config");
    assert_eq!(
        (config.state, config.message.as_deref()),
        (Empty, Some("the variable A1_PROV_UNSET_V1 is not set"))
    );
    assert!(!logs().text().contains("A1_PROV_UNSET_V1"));

    // No loaded built-in plugin of that id provides secrets: an unknown id,
    // and an installed plugin that declares the role, which is never a
    // provider and never listed.
    for provider in ["no-vault", "installed-vault"] {
        fx.write(&format!(
            "{CONFIG}{}",
            token(
                me,
                &format!("{{ provider = \"{provider}\", reference = \"x\" }}")
            )
        ));
        let st = fx.check_one(me, "token").await;
        let sentence = format!("no plugin named {provider} provides secrets");
        assert_eq!(
            (st.state, st.message.as_deref()),
            (Unavailable, Some(sentence.as_str()))
        );
        assert!(!logs().text().contains(&sentence));
        let before = fx.read();
        let err = fx
            .svc
            .set_pointer(me, "token", &provider_in(provider, "x"))
            .await
            .unwrap_err();
        assert!(matches!(err, SecretsError::UnknownProvider), "{err:?}");
        assert_eq!(err.to_string(), "no plugin by that name provides secrets");
        assert_eq!(fx.read(), before);
        assert_eq!(fx.svc.overview().await.providers, [vault_info(true, None)]);
    }
    assert!(logged(
        me,
        "token",
        "unavailable",
        "its entry's provider does not provide secrets"
    ));
    assert_eq!(fx.vault.calls().len(), 1, "nothing above ran the vault");
}

// The vault's own secret can take a while (a command of its own): a vault
// turned off meanwhile runs nothing.
#[tokio::test]
async fn a_provider_turned_off_while_its_own_secret_resolves_runs_nothing() {
    let scratch = TempDir::new().unwrap();
    let (started, go, config) = (
        scratch.path().join("started"),
        scratch.path().join("go"),
        scratch.path().join("config.sh"),
    );
    // Its own 10 s limit ends it, should the test stop before `go`.
    script(
        &config,
        &format!(
            "echo started >> '{}'; until [ -e '{}' ]; do sleep 0.02; done; echo cfg-5ecret",
            started.display(),
            go.display()
        ),
    );
    let fx = Fx::new(&with_config(
        &format!("{{ command = [\"sh\", \"{}\"] }}", config.display()),
        JIRA,
    ))
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    let turn_off = async {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !started.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "its own secret's command never started"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        fx.m.set_enabled("fake-vault", false).await.unwrap();
        fs::write(&go, "").unwrap();
    };
    let (answer, ()) = tokio::join!(value(&fx, "jira-plug", "token"), turn_off);
    assert_eq!(answer, None);
    let o = fx.svc.overview().await;
    let token = secret(&o, "jira-plug", "token");
    assert_eq!(
        (token.state, token.message.as_deref()),
        (Unavailable, Some(TURNED_OFF))
    );
    assert_eq!(
        secret(&o, "fake-vault", "config").state,
        SecretState::Ok,
        "its own secret resolved"
    );
    assert!(fx.vault.calls().is_empty(), "the vault never ran");
}

#[tokio::test]
async fn a_provider_secret_resolves_immediately_at_startup_without_waiting() {
    let fx = Fx::new(&format!("{CONFIG}{JIRA}")).await;
    fx.vault.set("value", "vault-5ecret\n");
    let began = tokio::time::Instant::now();
    assert_eq!(
        value(&fx, "jira-plug", "token").await.as_deref(),
        Some("vault-5ecret")
    );
    assert!(began.elapsed() < Duration::from_secs(5), "startup waited");
    assert_eq!(fx.vault.calls().len(), 1);
    assert_eq!(fx.svc.overview().await.providers, [vault_info(true, None)]);
}

// A service created with no manager view (`None`) reports providers as
// turned off immediately without any 10-second `CONNECT_WAIT` stall.
#[tokio::test(start_paused = true)]
async fn a_provider_without_a_view_is_turned_off_immediately() {
    logs();
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    let vault = FakeVault::new(dir.path());
    let jira = Arc::<Counting>::default();
    let svc = SecretsService::new(
        &Paths { home: home.clone() },
        &[vault_plugin(), consumer("jira-plug", &jira)],
        vault.finder(),
        EventBus::new(64),
        None,
    );
    let file = home.join("secrets.toml");
    fs::write(&file, format!("{CONFIG}{JIRA}")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    vault.set("value", "vault-5ecret\n");

    let began = tokio::time::Instant::now();
    let o = svc
        .check(CheckScope::Plugin("jira-plug".into()))
        .await
        .unwrap();
    let st = secret(&o, "jira-plug", "token");
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Unavailable, Some(TURNED_OFF))
    );
    assert!(began.elapsed() < Duration::from_millis(100), "it waited");
    assert!(vault.calls().is_empty());
}

// Review Focus 4.
#[tokio::test]
async fn a_provider_s_own_secret_cannot_point_at_a_provider() {
    // A vault and a plugin of their own: this test looks for their lines in
    // the log.
    let (vault, me) = ("own-vault", "own-plug");
    let file = |config: &str| {
        format!(
            "[{vault}]\nconfig = {config}\n{}",
            token(
                me,
                &format!("{{ provider = \"{vault}\", reference = \"team/jira-token\" }}")
            )
        )
    };
    let fx = Fx::start(
        &file("{ command = [\"sh\", \"-c\", \"echo cfg-5ecret\"] }"),
        Setup {
            vault: VAULT_MANIFEST.replace("id = \"fake-vault\"", &format!("id = \"{vault}\"")),
            consumer: me,
            spare: true,
            ..Setup::default()
        },
    )
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    let before = fx.read();
    for provider in [vault, "spare-vault", "no-vault"] {
        let err = fx
            .svc
            .set_pointer(vault, "config", &provider_in(provider, "x"))
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                SecretsError::InvalidPointer("A provider's own secret cannot point at a provider.")
            ),
            "{provider}: {err:?}"
        );
        assert_eq!(fx.read(), before, "{provider}: the file is unchanged");
    }

    // Written by hand: itself, or another provider. Nothing waits on
    // itself, and the vault never runs. The bound catches a wait on itself
    // only: it is no pace the checks must keep.
    tokio::time::timeout(Duration::from_secs(60), async {
        for provider in [vault, "spare-vault"] {
            fx.write(&file(&format!(
                "{{ provider = \"{provider}\", reference = \"x\" }}"
            )));
            let o = fx.svc.check(CheckScope::All).await.unwrap();
            let config = secret(&o, vault, "config");
            assert_eq!(
                (config.state, config.message.as_deref()),
                (Failed, Some(OWN_SECRET)),
                "{provider}"
            );
            let token = secret(&o, me, "token");
            assert_eq!(
                (token.state, token.message.as_deref()),
                (
                    Unavailable,
                    Some("Fake Vault is not set up: a provider's own secret cannot point at a provider")
                ),
                "{provider}"
            );
        }
    })
    .await
    .expect("nothing waited on itself (the checks did not end within 60 s)");
    assert!(fx.vault.calls().is_empty());
    assert!(logged(vault, "config", "failed", OWN_SECRET));
    assert!(logged(
        me,
        "token",
        "unavailable",
        "its entry's provider is not set up"
    ));
}

#[tokio::test]
async fn two_plugins_with_one_reference_run_the_provider_once() {
    let shared = "{ provider = \"fake-vault\", reference = \"team/shared\" }";
    let fx = Fx::new(&format!(
        "{CONFIG}[jira-plug]\ntoken = {shared}\n[other-plug]\ntoken = {shared}\n"
    ))
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    fx.vault.set("delay", "0.3");
    let (a, b) = tokio::join!(
        value(&fx, "jira-plug", "token"),
        value(&fx, "other-plug", "token")
    );
    assert_eq!(a.as_deref(), Some("vault-5ecret"));
    assert_eq!(b.as_deref(), Some("vault-5ecret"));
    assert_eq!(fx.vault.calls(), ["get team/shared"]);
}

// In real use a provider's command can ask its owner to unlock a vault: it
// runs no more often than the design says. Each bound, counted in the
// vault's `calls.log` and the scripts' own logs.
#[tokio::test]
async fn the_provider_runs_once_per_reference_while_its_answer_is_remembered() {
    let scratch = TempDir::new().unwrap();
    let (config_runs, other_runs) = (
        scratch.path().join("config.log"),
        scratch.path().join("other.log"),
    );
    let (config, other) = (
        scratch.path().join("config.sh"),
        scratch.path().join("other.sh"),
    );
    script(
        &config,
        &format!("echo run >> '{}'; echo cfg-5ecret", config_runs.display()),
    );
    script(
        &other,
        &format!("echo run >> '{}'; echo other-5ecret", other_runs.display()),
    );
    let shared = "{ provider = \"fake-vault\", reference = \"team/shared\" }";
    let fx = Fx::new(&format!(
        "[fake-vault]\nconfig = {{ command = [\"sh\", \"{}\"] }}\n\
         [jira-plug]\ntoken = {shared}\n[other-plug]\ntoken = {shared}\n",
        config.display()
    ))
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    fx.vault.set("delay", "0.3");

    // Ten resolutions of one reference at once: one run.
    let asked: Vec<_> = (0..10)
        .map(|n| {
            value(
                &fx,
                if n % 2 == 0 {
                    "jira-plug"
                } else {
                    "other-plug"
                },
                "token",
            )
        })
        .collect();
    for answer in futures::future::join_all(asked).await {
        assert_eq!(answer.as_deref(), Some("vault-5ecret"));
    }
    assert_eq!(fx.vault.calls().len(), 1, "ten at once");
    assert_eq!(count(&config_runs), 1, "its own secret, resolved once");
    fx.vault.clear("delay");

    // A check of everything: each distinct reference once, not once per
    // plugin that points at it.
    fx.svc.check(CheckScope::All).await.unwrap();
    assert_eq!(fx.vault.calls().len(), 2, "a check of everything");
    assert_eq!(count(&config_runs), 2);

    // Forgetting the provider drops its references' answers and nothing
    // else's.
    fx.write(&format!(
        "[fake-vault]\nconfig = {{ command = [\"sh\", \"{}\"] }}\n\
         [jira-plug]\ntoken = {shared}\n[other-plug]\ntoken = {{ command = [\"sh\", \"{}\"] }}\n",
        config.display(),
        other.display()
    ));
    for plugin in ["jira-plug", "other-plug"] {
        assert!(value(&fx, plugin, "token").await.is_some());
    }
    let (vault_runs, own_runs) = (fx.vault.calls().len(), count(&config_runs));
    assert_eq!(count(&other_runs), 1);
    fx.svc.forget(&id("fake-vault"));
    for plugin in ["jira-plug", "other-plug"] {
        assert!(value(&fx, plugin, "token").await.is_some());
    }
    assert_eq!(fx.vault.calls().len(), vault_runs + 1, "its reference");
    assert_eq!(count(&config_runs), own_runs + 1, "its own entry");
    assert_eq!(count(&other_runs), 1, "another plugin's command");
    // Forgetting another plugin keeps the provider's answers.
    fx.svc.forget(&id("other-plug"));
    assert!(value(&fx, "jira-plug", "token").await.is_some());
    assert_eq!(fx.vault.calls().len(), vault_runs + 1);

    // A failure is remembered 30 s, and then asked again. The clock is
    // paused only while no command runs. The failure arrived between
    // `asked` and `answered`, however long the machine took to get to the
    // pause: the clock is moved to 29 s after `asked`, so less than 30 s
    // after the failure, and then to 31 s after `answered`, so more.
    fx.vault.set("signed-out", "");
    fx.svc.forget(&id("jira-plug"));
    let asked = tokio::time::Instant::now();
    assert_eq!(value(&fx, "jira-plug", "token").await, None);
    let answered = tokio::time::Instant::now();
    tokio::time::pause();
    let runs = fx.vault.calls().len();
    tokio::time::advance(Duration::from_secs(29).saturating_sub(asked.elapsed())).await;
    for _ in 0..3 {
        assert_eq!(value(&fx, "jira-plug", "token").await, None);
    }
    assert_eq!(fx.vault.calls().len(), runs, "remembered, not run");
    tokio::time::advance(Duration::from_secs(31).saturating_sub(answered.elapsed())).await;
    tokio::time::resume();
    assert_eq!(value(&fx, "jira-plug", "token").await, None);
    assert_eq!(fx.vault.calls().len(), runs + 1, "run again past 30 s");
}

// Review Focus 5: a vault turned off after it answered gives nothing it
// remembered, without a check; turned on again, it is asked again.
#[tokio::test]
async fn a_provider_turned_off_after_it_answered_gives_nothing_it_remembered() {
    let me = "off-plug";
    let fx = fixture_for(me, Setup::default()).await;
    fx.vault.set("value", "vault-5ecret\n");
    assert_eq!(
        value(&fx, me, "token").await.as_deref(),
        Some("vault-5ecret")
    );

    fx.m.set_enabled("fake-vault", false).await.unwrap();
    fx.vault.set("value", "vault-new-5ecret\n");
    for _ in 0..2 {
        assert_eq!(value(&fx, me, "token").await, None, "the remembered value");
    }
    let o = fx.svc.overview().await;
    let st = secret(&o, me, "token");
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Unavailable, Some(TURNED_OFF))
    );
    assert_eq!(o.providers, [vault_info(false, Some(TURNED_OFF))]);
    assert!(logged(
        me,
        "token",
        "unavailable",
        "its entry's provider is turned off"
    ));
    assert_eq!(fx.vault.calls().len(), 1, "nothing ran while it was off");

    // On again: the next resolution runs the vault, and nothing it answered
    // before the turn-off is given.
    fx.m.set_enabled("fake-vault", true).await.unwrap();
    assert_eq!(
        value(&fx, me, "token").await.as_deref(),
        Some("vault-new-5ecret")
    );
    assert_eq!(fx.vault.calls().len(), 2);

    // A daemon stopping turns every provider off, its remembered values too.
    fx.m.shutdown().await;
    assert_eq!(value(&fx, me, "token").await, None);
    let o = fx.svc.overview().await;
    let st = secret(&o, me, "token");
    assert_eq!(
        (st.state, st.message.as_deref()),
        (Unavailable, Some(TURNED_OFF))
    );
    assert_eq!(fx.vault.calls().len(), 2);
}

// An install of the vault's command through the app is seen at once: what
// the vault answered while its command was missing is forgotten.
#[tokio::test]
async fn an_install_of_the_provider_s_command_is_seen_at_once() {
    let fx = Fx::start(
        &format!("{CONFIG}{JIRA}"),
        Setup {
            vault: VAULT_MANIFEST.replace(
                "label = \"Fake Vault CLI\"\n",
                "label = \"Fake Vault CLI\"\ninstall = { mise = \"fake-vault\" }\n",
            ),
            ..Setup::default()
        },
    )
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    // A fake mise in the finder's own directory: it records its arguments.
    let mise_log = fx.dir.path().join("mise.log");
    script(
        &fx.vault.bin.join("mise"),
        &format!("printf '%s\\n' \"$*\" >> '{}'", mise_log.display()),
    );
    fs::remove_file(fx.vault.bin.join("fake-vault")).unwrap();
    assert_eq!(value(&fx, "jira-plug", "token").await, None);
    // What the install puts on the path. Until it is asked for, the answer
    // "not installed" is remembered.
    FakeVault::new(fx.dir.path());
    assert_eq!(value(&fx, "jira-plug", "token").await, None, "remembered");
    assert!(fx.vault.calls().is_empty());

    fx.m.install_command("fake-vault", "fake-vault")
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(&mise_log).unwrap(),
        "use --global fake-vault\n"
    );
    assert_eq!(
        value(&fx, "jira-plug", "token").await.as_deref(),
        Some("vault-5ecret")
    );
    assert_eq!(fx.vault.calls(), ["get team/jira-token"]);
}

// A vault whose manifest sets a `min_version` is checked before it runs:
// its version is read without its secrets.
#[tokio::test]
async fn a_provider_s_command_is_checked_for_its_version_before_it_runs() {
    let me = "version-plug";
    let fx = fixture_for(
        me,
        Setup {
            vault: VAULT_MANIFEST.replace(
                "label = \"Fake Vault CLI\"\n",
                "label = \"Fake Vault CLI\"\nmin_version = \"2.0.0\"\n",
            ),
            ..Setup::default()
        },
    )
    .await;
    fx.vault.set("value", "vault-5ecret\n");
    for (version, sentence, log) in [
        (
            None,
            "Fake Vault needs Fake Vault CLI (fake-vault): could not read its version",
            "its entry's provider's command's version could not be read",
        ),
        (
            Some("fake-vault 1.4.0\n"),
            "Fake Vault needs Fake Vault CLI (fake-vault): older than the required version 2.0.0",
            "its entry's provider's command is too old",
        ),
    ] {
        if let Some(version) = version {
            fx.vault.set("version", version);
        }
        let st = fx.check_one(me, "token").await;
        assert_eq!(
            (st.state, st.message.as_deref()),
            (Unavailable, Some(sentence))
        );
        assert!(logged(me, "token", "unavailable", log), "{log}");
        // The overview's provider runs nothing, so it does not know.
        assert_eq!(fx.svc.overview().await.providers, [vault_info(true, None)]);
    }
    fx.vault.set("version", "fake-vault 2.1.0\n");
    let st = fx.check_one(me, "token").await;
    assert_eq!((st.state, st.message.as_deref()), (SecretState::Ok, None));
    assert_eq!(
        fx.vault.calls(),
        ["--version", "--version", "--version", "get team/jira-token"]
    );
    let given = fx
        .vault
        .env_log()
        .lines()
        .filter(|line| line.starts_with("FAKE_VAULT_CONFIG="))
        .count();
    assert_eq!(given, 1, "only the run for the reference had its secret");
}

// Review Focus 1: a vault signed out, then signed in. Every plugin that
// points at it waits in `needs_auth`; after the sign-in, one check brings
// them all back, with no other step, and their runs ask the vault nothing
// more.
#[tokio::test]
async fn one_check_after_signing_in_renews_every_plugin_that_waited_on_the_vault() {
    let fx = Fx::new(&format!("{CONFIG}{JIRA}{}", token("other-plug", TEAM_JIRA))).await;
    let both = ["jira-plug", "other-plug"];
    let held = PluginState::NeedsAuth {
        missing: vec!["token".into()],
        message: "token: Fake Vault is not signed in".into(),
    };
    fx.vault.set("signed-out", "");
    fx.enable_one_by_one(&both).await;
    for id in both {
        assert_eq!(fx.state(id).await, held, "{id}");
    }
    assert_eq!(fx.vault.calls().len(), 2, "one run as each was enabled");

    // A check while the vault is still signed out renews nothing: a
    // renewal would publish the plugin, even one held again at once.
    let updates = || both.map(|id| fx.updates_of(id));
    let before = updates();
    fx.svc.check(CheckScope::All).await.unwrap();
    fx.m.run_due().await;
    for id in both {
        assert_eq!(fx.state(id).await, held, "{id}: still signed out");
    }
    assert_eq!(updates(), before, "nothing was renewed");
    assert_eq!(fx.vault.calls().len(), 3, "the check asked it once");

    // Signed in: the plugins are held until a check asks again (the vault's
    // answer was remembered for 30 s).
    fx.vault.clear("signed-out");
    fx.vault.set("value", "vault-5ecret\n");
    fx.m.run_due().await;
    for id in both {
        assert_eq!(fx.state(id).await, held, "{id}: held until asked");
    }
    assert_eq!(fx.vault.calls().len(), 3);

    let o = fx.svc.check(CheckScope::All).await.unwrap();
    for id in both {
        assert_eq!(secret(&o, id, "token").state, SecretState::Ok, "{id}");
    }
    fx.m.run_due().await;
    for id in both {
        assert_eq!(fx.state(id).await, PluginState::Ready, "{id}");
    }
    assert_eq!(
        (fx.jira.calls(), fx.other.calls()),
        (1, 1),
        "each ran once, with no other step"
    );
    assert_eq!(
        fx.vault.calls().len(),
        4,
        "one run for the check, shared by both plugins; none for their runs"
    );

    // A check that finds nothing held renews nothing: no plugin runs again.
    fx.svc.check(CheckScope::All).await.unwrap();
    fx.m.run_due().await;
    assert_eq!((fx.jira.calls(), fx.other.calls()), (1, 1));
}

// Which plugins a check renews: those of its scope that are held because a
// secret did not resolve, and whose every declared secret now resolves.
// Never one whose own service refused the credentials it was given (a check
// would cost that service another refused sign-in), and never one that is
// not held.
#[tokio::test]
async fn a_check_renews_only_the_held_plugins_of_its_scope_whose_every_secret_resolves() {
    let fx = Fx::start(
        &format!(
            "{CONFIG}{JIRA}{}[pair-plug]\ntoken = {TEAM_JIRA}\nzone = {{ env = \"A1P2_T5_UNSET_ZONE_V1\" }}\n",
            token("other-plug", TEAM_JIRA)
        ),
        Setup {
            pair: true,
            ..Setup::default()
        },
    )
    .await;
    let all = ["jira-plug", "other-plug", "pair-plug"];
    fx.vault.set("signed-out", "");
    fx.enable_one_by_one(&all).await;
    for id in all {
        let state = fx.state(id).await;
        assert!(held_for_a_secret(&state), "{id}: {state:?}");
    }
    fx.vault.clear("signed-out");
    fx.vault.set("value", "vault-5ecret\n");
    let calls = || (fx.jira.calls(), fx.other.calls(), fx.pair.calls());
    // A plugin renewed and held again at once (its run finds a secret
    // missing) calls nothing, but its renewal is published.
    let updates = || all.map(|id| fx.updates_of(id));

    // A check of one plugin renews that plugin only.
    let before = updates();
    assert_eq!(
        fx.check_one("jira-plug", "token").await.state,
        SecretState::Ok
    );
    fx.m.run_due().await;
    assert_eq!(fx.state("jira-plug").await, PluginState::Ready);
    for id in ["other-plug", "pair-plug"] {
        let state = fx.state(id).await;
        assert!(held_for_a_secret(&state), "{id}: {state:?}");
    }
    assert_eq!(calls(), (1, 0, 0));
    assert_eq!(updates()[1..], before[1..], "only jira-plug was renewed");

    // A check of everything: `other-plug` is renewed, and its service then
    // refuses the token. `pair-plug`'s token resolves but its zone does not:
    // it is not renewed. `jira-plug`, not held, does not run again.
    fx.other.refuses.store(true, Ordering::SeqCst);
    let before = updates();
    let o = fx.svc.check(CheckScope::All).await.unwrap();
    assert_eq!(secret(&o, "pair-plug", "token").state, SecretState::Ok);
    assert_ne!(secret(&o, "pair-plug", "zone").state, SecretState::Ok);
    fx.m.run_due().await;
    let refused = fx.state("other-plug").await;
    assert!(
        matches!(&refused, PluginState::NeedsAuth { missing, .. } if missing.is_empty()),
        "{refused:?}"
    );
    let pair = fx.state("pair-plug").await;
    assert!(held_for_a_secret(&pair), "{pair:?}");
    assert_eq!(fx.state("jira-plug").await, PluginState::Ready);
    assert_eq!(calls(), (1, 1, 0));
    let after = updates();
    assert_eq!(
        after[0], before[0],
        "jira-plug, not held, was left as it is"
    );
    assert_eq!(after[2], before[2], "pair-plug was not renewed");

    // Its secrets still resolve, but its service refused them: a check does
    // not renew it, and nothing else runs either.
    let before = updates();
    fx.svc.check(CheckScope::All).await.unwrap();
    assert_eq!(
        fx.check_one("other-plug", "token").await.state,
        SecretState::Ok
    );
    fx.m.run_due().await;
    assert_eq!(fx.state("other-plug").await, refused);
    assert_eq!(calls(), (1, 1, 0));
    assert_eq!(updates(), before, "nothing was renewed");
}

#[tokio::test]
async fn provider_command_receives_op_allowlist_and_drops_ambient_secrets() {
    struct Unset(&'static str);
    impl Drop for Unset {
        fn drop(&mut self) {
            std::env::remove_var(self.0);
        }
    }
    std::env::set_var("AWS_SECRET_ACCESS_KEY", "aws-ambient-5ecret");
    let _aws = Unset("AWS_SECRET_ACCESS_KEY");
    std::env::set_var("OPENAI_API_KEY", "sk-openai-ambient-5ecret");
    let _openai = Unset("OPENAI_API_KEY");
    std::env::set_var("GH_CONFIG_DIR", "/ambient/gh-cfg");
    let _gh = Unset("GH_CONFIG_DIR");
    std::env::set_var("OP_SERVICE_ACCOUNT_TOKEN", "ops-provider-5ecret");
    let _op = Unset("OP_SERVICE_ACCOUNT_TOKEN");

    let fx = Fx::new(&format!("{CONFIG}{JIRA}")).await;
    let dump = fx.dir.path().join("provider-env.txt");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 0.1.0; exit 0; fi\n\
         env > '{}'\necho resolved-5ecret\n",
        dump.display()
    );
    let bin = fx.vault.bin.join("fake-vault");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

    let status = fx.check_one("jira-plug", "token").await;
    assert_eq!(status.state, SecretState::Ok);

    let env_text = fs::read_to_string(&dump).unwrap();
    let names: Vec<&str> = env_text
        .lines()
        .filter_map(|line| line.split_once('=').map(|(k, _)| k))
        .collect();
    assert!(names.contains(&"PATH"), "{names:?}");
    assert!(names.contains(&"HOME"), "{names:?}");
    assert!(
        env_text.contains("OP_SERVICE_ACCOUNT_TOKEN=ops-provider-5ecret"),
        "{names:?}"
    );
    assert!(
        env_text.contains("FAKE_VAULT_CONFIG=cfg-5ecret"),
        "{names:?}"
    );
    for forbidden in ["AWS_SECRET_ACCESS_KEY", "OPENAI_API_KEY", "GH_CONFIG_DIR"] {
        assert!(
            !names.contains(&forbidden),
            "provider command leaked {forbidden}: {names:?}"
        );
    }
    fx.m.shutdown().await;
}
