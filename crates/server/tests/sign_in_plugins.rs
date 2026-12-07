//! A plugin's and a provider's sign-in check: A1's check of the secrets, then
//! the declared `check`, read by its exit status alone.
//!
//! The vault is the made-up `fake-vault` and the GitHub-like plugin's `gh` is
//! a copy of `tests/bin/fake-gh`, both in the test's own `bin`, the only
//! place the manager's and the service's `CommandFinder` look: no real
//! program is run. Every made-up value holds `5ecret`.
#![cfg(unix)]

mod common;

use std::fmt::Display;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use smithagents_core::sign_ins::SignInState;
use smithagents_plugin_host::CommandRunError;
use smithagents_server::events::EventBus;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{ManagerConfig, ManagerError, Origin, PluginManager};
use smithagents_server::programs::ProgramService;
use smithagents_server::secrets::SecretsService;
use smithagents_server::sign_ins::declared::{check_secrets, declared_outcome, run_declared};
use smithagents_server::sign_ins::sources::DaemonSources;
use smithagents_server::sign_ins::{DeclaredCheck, RowCheck, SignInOptions, SignInSources};
use smithagents_server::store::Store;
use tempfile::TempDir;

use common::feedback::FakeCommands;
use common::logs::logs;
use common::vault::{vault_plugin_of, FakeVault, VAULT_MANIFEST};

/// A GitHub-like built-in plugin: a `gh` command, a `token` secret from
/// `gh auth token`, and the table of the real plugin.
const GITHUB_LIKE: &str = r#"id = "github-like"
name = "GitHub Like"
version = "0.1.0"
contract = 1
host = "in-process"
hosts = ["api.example.com"]

[[commands]]
name = "gh"
label = "GitHub CLI"

[[secrets]]
key = "token"
label = "GitHub sign-in"
help = "Run: gh auth login"
from_command = { command = "gh", args = ["auth", "token"] }

[sign_in.command]
command = "gh"
sign_in = ["auth", "login"]
sign_out = ["auth", "logout"]
"#;

/// The vault's own secret, from a command pointer written by hand.
const CONFIG: &str = "[fake-vault]\nconfig = { command = [\"sh\", \"-c\", \"echo cfg-5ecret\"] }\n";

fn must<T, E: Display>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|e| panic!("{what}: {e}"))
}

struct Fx {
    _dir: TempDir,
    store: Store,
    manager: PluginManager,
    secrets: SecretsService,
    vault: FakeVault,
    gh: FakeCommands,
}

impl Fx {
    /// The vault, loaded with `origin`, and the GitHub-like built-in plugin,
    /// started with the secrets service as the manager's source.
    async fn start(origin: Origin) -> Result<Fx, String> {
        logs();
        let dir = TempDir::new().map_err(|e| e.to_string())?;
        let home = dir.path().join("home");
        fs::create_dir(&home).map_err(|e| e.to_string())?;
        let vault = FakeVault::new(dir.path());
        let gh = FakeCommands::new(dir.path(), true, false);
        let file = home.join("secrets.toml");
        fs::write(&file, CONFIG).map_err(|e| e.to_string())?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        let plugins = || {
            vec![
                vault_plugin_of(VAULT_MANIFEST, origin),
                vault_plugin_of(GITHUB_LIKE, Origin::Builtin),
            ]
        };
        let bus = EventBus::new(256);
        let store = Store::open_in_memory().await.map_err(|e| e.to_string())?;
        let kept_store = store.clone();
        let cfg = ManagerConfig {
            commands: vault.finder(),
            ..ManagerConfig::default()
        };
        let paths = Paths { home };
        let finder = vault.finder();
        let bus_for_secrets = bus.clone();
        let (manager, secrets) =
            PluginManager::start_with_secrets(store, bus, plugins(), cfg, |view, loaded| {
                let svc = SecretsService::new(&paths, loaded, finder, bus_for_secrets, Some(view));
                (Arc::new(svc.clone()), svc)
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok(Fx {
            _dir: dir,
            store: kept_store,
            manager,
            secrets,
            vault,
            gh,
        })
    }

    fn home(&self) -> &Path {
        self._dir.path()
    }

    fn gh_calls(&self) -> Vec<String> {
        self.gh.calls()
    }
}

/// The `DeclaredCheck` of the vault's `[sign_in]`.
fn vault_check() -> DeclaredCheck {
    DeclaredCheck {
        plugin_id: "fake-vault".into(),
        name: "Fake Vault".into(),
        command: "fake-vault".into(),
        label: "Fake Vault CLI".into(),
        args: vec!["status".into()],
        signed_out_exit: vec![4],
    }
}

#[tokio::test]
async fn the_vault_s_check_reads_its_exit_and_never_signs_in_or_out() {
    let fx = must(Fx::start(Origin::Builtin).await, "fixture");
    fx.vault.set("signed-out", "");
    let ended = run_declared(&fx.manager, &vault_check(), fx.home()).await;
    assert!(
        matches!(
            ended,
            Err(ManagerError::Command(CommandRunError::Failed {
                status: Some(4)
            }))
        ),
        "{ended:?}"
    );
    let c = declared_outcome(&vault_check(), ended, Utc::now());
    assert_eq!(c.state, SignInState::SignedOut);
    fx.vault.clear("signed-out");
    must(
        run_declared(&fx.manager, &vault_check(), fx.home()).await,
        "a check that exits 0",
    );
    assert_eq!(fx.vault.calls(), ["status", "status"]);
    assert!(
        fx.vault.env_log().contains("FAKE_VAULT_CONFIG="),
        "its env secret reaches it"
    );
    assert!(!fx
        .vault
        .calls()
        .iter()
        .any(|c| c.contains("login") || c.contains("logout")));
}

#[tokio::test]
async fn a_failing_check_s_output_is_never_read() {
    let fx = must(Fx::start(Origin::Builtin).await, "fixture");
    fx.vault.set("fail", "");
    let ended = run_declared(&fx.manager, &vault_check(), fx.home()).await;
    let c = declared_outcome(&vault_check(), ended, Utc::now());
    assert_eq!(c.state, SignInState::Unknown);
    let said = format!("{c:?}");
    assert!(!said.contains("LEAK-vault"), "{said}");
    let log = logs().text();
    assert!(
        !log.contains("LEAK-vault"),
        "the log holds what the check printed"
    );
}

#[tokio::test]
async fn a_plugin_s_check_is_a1_s_and_never_runs_gh_s_login() {
    let fx = must(Fx::start(Origin::Builtin).await, "fixture");
    check_secrets(&fx.secrets, &["github-like".into()]).await;
    let calls = fx.gh_calls();
    assert!(calls.iter().any(|c| c == "auth token"), "{calls:?}");
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("auth login") || c.starts_with("auth logout")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_plugin_that_is_not_loaded_is_skipped_and_the_rest_are_checked() {
    let fx = must(Fx::start(Origin::Builtin).await, "fixture");
    check_secrets(
        &fx.secrets,
        &["no-such-plugin".into(), "github-like".into()],
    )
    .await;
    assert!(fx.gh_calls().iter().any(|c| c == "auth token"));
    let warned = logs().lines_with(&["no-such-plugin", "WARN"]);
    assert!(warned.is_empty(), "a vanished plugin warns: {warned:?}");
}

#[tokio::test]
async fn an_installed_plugin_s_check_never_runs() {
    let fx = must(Fx::start(Origin::Installed).await, "fixture");
    let ended = run_declared(&fx.manager, &vault_check(), fx.home()).await;
    assert!(matches!(ended, Err(ManagerError::NotAllowed)), "{ended:?}");
    assert!(fx.vault.calls().is_empty(), "{:?}", fx.vault.calls());
    let c = declared_outcome(&vault_check(), ended, Utc::now());
    assert_eq!((c.state, c.message), (SignInState::Unknown, None));
}

#[tokio::test]
async fn a_plugin_row_checked_by_the_secrets_service_alone_backs_off_and_is_logged() {
    let fx = must(Fx::start(Origin::Builtin).await, "fixture");
    let home = fx.home().join("home");
    let programs = ProgramService::new(fx.manager.clone());
    let sources = DaemonSources::new(
        fx.store.clone(),
        fx.secrets.clone(),
        fx.manager.clone(),
        programs,
        home,
    );
    let record = sources.load().await;
    let row_of = |rows: Vec<smithagents_server::sign_ins::RowPlan>| {
        rows.into_iter()
            .find(|plan| plan.row.id == "plugin:github-like")
            .unwrap_or_else(|| panic!("no row of the GitHub-like plugin"))
    };
    let plan = row_of(sources.rows(&record).await);
    assert!(
        matches!(&plan.check, RowCheck::Plugin { declared: None, .. }),
        "a row with no check of its own"
    );
    let before = Utc::now();
    let checked = sources
        .check(&plan, &record, &SignInOptions::default())
        .await;
    // Its check ends with a result of its own, so the schedule counts it
    // (an `unknown` one waits twice as long: the service's tests) and the
    // log says how it ended.
    let checked = checked.unwrap_or_else(|| panic!("a check that left nothing"));
    assert!(checked.at >= before);
    // The sentence follows the secrets as they are now.
    let fresh = row_of(sources.rows(&record).await);
    assert_eq!(
        (checked.state, checked.message),
        (fresh.row.state, fresh.row.message)
    );
    let said = logs().lines_with(&["plugin:github-like", "a sign-in was checked"]);
    assert!(!said.is_empty(), "the end is logged");
    assert!(said.iter().all(|line| !line.contains("5ecret")), "{said:?}");
}
