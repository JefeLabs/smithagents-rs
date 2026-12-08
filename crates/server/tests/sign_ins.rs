//! The sign-in service over a daemon's own parts: a store on a file, the
//! embedded agent plugins, the made-up `fake-vault` and a GitHub-like
//! plugin, the secrets service and the program service.
//!
//! No real program runs. Every finder of the fixture searches only the
//! test's own `bin`: `claude` is a guarded wrapper around the tree's
//! `fake-claude`, `gh` a copy of `fake-gh` and `fake-vault` its own copy. All
//! made-up values: `owner@example.com`, `Example Org`, `LEAK-5ecret`.
#![cfg(unix)]

mod common;

use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request};
use axum::Router;
use chrono::Utc;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::palette::palette;
use smithagents_core::program::HoldReason;
use smithagents_core::sign_ins::{
    SignIn, SignInAgentsRequest, SignInChoice, SignInState, TurnFound,
};
use smithagents_plugin_host::{CommandOverride, OverrideTo, Secret};
use smithagents_server::api::{router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::claude_parser::parse_events;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::{HarnessEvent, SignInReading};
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::limits::SystemClock;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, Origin, PluginManager};
use smithagents_server::program_hold::hold_sentence;
use smithagents_server::programs::ProgramService;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::{AgentEnv, AgentEnvSource, EnvRefusal, SecretsService};
use smithagents_server::service::{AgentService, AgentServiceConfig, ServiceError};
use smithagents_server::sign_ins::assignment::{digest, under, Assignment, Origin as HoldOrigin};
use smithagents_server::sign_ins::claude::{run_auth_status_from, StatusRun, CHECK_TIMEOUT};
use smithagents_server::sign_ins::record::SignInsRecord;
use smithagents_server::sign_ins::sources::DaemonSources;
use smithagents_server::sign_ins::{
    AgentSessions, AgentsBusy, QuietAgents, SignInError, SignInOptions, SignInService,
    SignInSources,
};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::ConnectOptions;
use tempfile::TempDir;
use tokio::sync::broadcast::error::TryRecvError;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use common::feedback::FakeCommands;
use common::logs::logs;
use common::vault::{vault_plugin_of, FakeVault, VAULT_MANIFEST};

/// A GitHub-like built-in plugin: a `gh` command, a `token` secret from
/// `gh auth token`, and the table of the real plugin (no check).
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

const FAKE_CLAUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");

fn must<T, E: Display>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn sh_quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// What a test asks of its fixture.
#[derive(Default, Clone, Copy)]
struct Opts {
    /// Claude Code's check waits while the hold file exists.
    hold: bool,
    /// The vault's own secret is left unset.
    no_config: bool,
    /// The vault's plugin id, when a test needs a row no other test has.
    vault_id: Option<&'static str>,
    /// An open agent of Codex is in the store.
    codex_agent: bool,
    /// Claude Code's check starts a child of its own, sleeping, and waits
    /// for it; both pids are written to the records.
    child: bool,
    /// The settings row holds a version 1 record: Claude Code's flat
    /// assignment and a `refused` hold. Written before the service starts.
    v1_record: bool,
    /// The settings row holds Claude Code's `own_folder` choice. Written
    /// before the service starts.
    own_folder: bool,
    /// The settings row holds Claude Code's `secrets` choice, with no
    /// variable in `[agent_env]`: its pointer is gone. Written before the
    /// service starts.
    secrets_choice: bool,
    /// The settings row holds Codex's `own_folder` choice. Written before
    /// the service starts.
    codex_own_folder: bool,
    /// The settings row holds Codex's `secrets` choice, with no variable in
    /// `[agent_env]`. Written before the service starts.
    codex_secrets: bool,
    /// The exit status of the stand-in's `claude auth status`.
    auth_exit: Option<u8>,
    /// The exit status of the stand-in's `claude auth logout`.
    logout_exit: Option<u8>,
    /// The stand-in's `claude auth` sleeps 5 s before it answers, and the
    /// sign-out gives up after 300 ms (no check runs in such a fixture).
    logout_hangs: bool,
    /// The service's options (`SignInService::with_options`); the default
    /// holds on both sides.
    options: SignInOptions,
    /// The program service keeps its holds in the store; `Broken` keeps them
    /// in another store that is closed, so a hold cannot be written.
    holds: Holds,
}

/// Where the fixture's program service keeps its holds.
#[derive(Default, Clone, Copy, PartialEq)]
enum Holds {
    /// In memory only (no store given).
    #[default]
    Memory,
    /// In the daemon's store.
    Kept,
    /// In a store that is closed.
    Broken,
}

/// A version 1 record, as the design wrote it: never written by any build.
const V1_RECORD: &str = r#"{"version": 1, "interval_mins": 30,
    "agents": {"choice": "secrets", "label": "API (work)", "assigned_on": "2026-11-29"},
    "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}}"#;

struct Fx {
    dir: TempDir,
    svc: SignInService,
    bus: EventBus,
    vault: FakeVault,
    records: PathBuf,
    /// The parts a router over the service needs.
    store: Store,
    manager: PluginManager,
    secrets: SecretsService,
    home: PathBuf,
    /// The program service the daemon's sources read the holds of.
    programs: ProgramService,
}

impl Fx {
    async fn start(opts: Opts) -> Result<Fx, String> {
        logs();
        let dir = TempDir::new().map_err(|e| e.to_string())?;
        let (home, records) = (dir.path().join("home"), dir.path().join("records"));
        for folder in [&home, &records] {
            fs::create_dir(folder).map_err(|e| e.to_string())?;
        }
        let vault_id = opts.vault_id.unwrap_or("fake-vault");
        let vault = FakeVault::new(dir.path());
        let _gh = FakeCommands::new(dir.path(), true, false);
        let claude = Fx::claude(dir.path(), &records, opts)?;
        if !opts.no_config {
            let file = home.join("secrets.toml");
            let config = CONFIG.replacen("[fake-vault]", &format!("[{vault_id}]"), 1);
            fs::write(&file, config).map_err(|e| e.to_string())?;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        let finder = vault.finder().with_override(
            "claude",
            CommandOverride {
                flag: "--claude-bin".into(),
                to: OverrideTo::Path(claude),
            },
        );
        let store = Store::open(&home.join("smithagents.db"))
            .await
            .map_err(|e| e.to_string())?;
        if opts.codex_agent {
            Fx::open_agent(&store, AgentProgram::Codex).await?;
        }
        let mut plugins: Vec<_> = embedded_plugins()
            .into_iter()
            .filter(|p| ["claude-code", "agy", "codex"].contains(&p.manifest.id().as_ref()))
            .collect();
        let vault_manifest =
            VAULT_MANIFEST.replacen("id = \"fake-vault\"", &format!("id = \"{vault_id}\""), 1);
        plugins.push(vault_plugin_of(&vault_manifest, Origin::Builtin));
        plugins.push(vault_plugin_of(GITHUB_LIKE, Origin::Builtin));
        let bus = EventBus::new(256);
        let cfg = ManagerConfig {
            commands: finder.clone(),
            ..ManagerConfig::default()
        };
        let paths = Paths { home: home.clone() };
        let bus_for_secrets = bus.clone();
        let (manager, secrets) = PluginManager::start_with_secrets(
            store.clone(),
            bus.clone(),
            plugins,
            cfg,
            |view, loaded| {
                let svc = SecretsService::new(&paths, loaded, finder, bus_for_secrets, Some(view));
                (Arc::new(svc.clone()), svc)
            },
        )
        .await
        .map_err(|e| e.to_string())?;
        if opts.v1_record {
            let record: Value = must(serde_json::from_str(V1_RECORD), "the version 1 record");
            must(
                store.set_setting("sign_ins", &record).await,
                "the version 1 record is stored",
            );
        }
        Fx::store_choice(&store, opts).await;
        let programs = Fx::programs(&manager, &store, dir.path(), opts.holds).await?;
        let mut sources = DaemonSources::new(
            store.clone(),
            secrets.clone(),
            manager.clone(),
            programs.clone(),
            home.clone(),
        );
        if opts.logout_hangs {
            sources = sources.with_logout_timeout(Duration::from_millis(300));
        }
        let svc = SignInService::new(Arc::new(sources), &bus, CancellationToken::new())
            .with_options(opts.options);
        Ok(Fx {
            dir,
            svc,
            bus,
            vault,
            records,
            store,
            manager,
            secrets,
            home,
            programs,
        })
    }

    /// Writes the settings row Claude Code's assignment of `opts` asks for
    /// (`own_folder` or `secrets`), if either.
    async fn store_choice(store: &Store, opts: Opts) {
        let chosen = [
            (
                AgentProgram::Codex,
                opts.codex_secrets,
                SignInChoice::Secrets,
            ),
            (
                AgentProgram::ClaudeCode,
                opts.own_folder,
                SignInChoice::OwnFolder,
            ),
            (
                AgentProgram::ClaudeCode,
                opts.secrets_choice,
                SignInChoice::Secrets,
            ),
            (
                AgentProgram::Codex,
                opts.codex_own_folder,
                SignInChoice::OwnFolder,
            ),
        ];
        let mut record = SignInsRecord::default();
        let mut stored = false;
        for (program, _, choice) in chosen.iter().filter(|(_, wanted, _)| *wanted) {
            let assigned = Assignment {
                choice: *choice,
                ..Assignment::default()
            };
            record.set_assignment(*program, &assigned);
            stored = true;
        }
        if !stored {
            return;
        }
        let record = must(serde_json::to_value(&record), "the choice's record");
        must(
            store.set_setting("sign_ins", &record).await,
            "the choice's record is stored",
        );
    }

    /// The program service, keeping its holds as `holds` says.
    async fn programs(
        manager: &PluginManager,
        store: &Store,
        root: &Path,
        holds: Holds,
    ) -> Result<ProgramService, String> {
        let programs = ProgramService::new(manager.clone());
        let kept = match holds {
            Holds::Memory => return Ok(programs),
            Holds::Kept => store.clone(),
            Holds::Broken => Store::open(&root.join("other.db"))
                .await
                .map_err(|e| e.to_string())?,
        };
        let programs = programs
            .with_holds(kept.clone(), Arc::new(SystemClock))
            .await
            .map_err(|e| e.to_string())?;
        if holds == Holds::Broken {
            // Opened and read once; from now on no hold can be written.
            kept.close().await;
        }
        Ok(programs)
    }

    /// `bin/claude`: a guarded wrapper that gives fake-claude its files.
    fn claude(root: &Path, records: &Path, opts: Opts) -> Result<PathBuf, String> {
        let status = records.join("status.json");
        fs::write(
            &status,
            r#"{"authMethod":"claude.ai","email":"owner@example.com","orgName":"Example Org","subscriptionType":"max"}"#,
        )
        .map_err(|e| e.to_string())?;
        let mut script = format!(
            "export FAKE_CLAUDE_VERSION='2.1.332 (Claude Code)'\nexport FAKE_CLAUDE_AUTH_LOG={}\nexport FAKE_CLAUDE_AUTH_STATUS_FILE={}\nexport FAKE_CLAUDE_AUTH_ENV_NAMES_FILE={}\n",
            sh_quoted(&records.join("auth.log")),
            sh_quoted(&status),
            sh_quoted(&records.join("auth-env-names")),
        );
        script.push_str(&format!(
            "export FAKE_CLAUDE_AUTH_FOLDER_LOG={}\n",
            sh_quoted(&records.join("auth-folders")),
        ));
        if let Some(code) = opts.auth_exit {
            script.push_str(&format!("export FAKE_CLAUDE_AUTH_STATUS_EXIT={code}\n"));
        }
        if let Some(code) = opts.logout_exit {
            script.push_str(&format!("export FAKE_CLAUDE_AUTH_LOGOUT_EXIT={code}\n"));
        }
        if opts.logout_hangs {
            script.push_str("export FAKE_CLAUDE_AUTH_SLEEP=5\n");
        }
        if opts.hold {
            let hold = records.join("hold");
            fs::write(&hold, "").map_err(|e| e.to_string())?;
            script.push_str(&format!(
                "export FAKE_CLAUDE_AUTH_HOLD_FILE={}\n",
                sh_quoted(&hold)
            ));
        }
        if opts.child {
            // The stand-in's own pid (`exec` keeps it) and, through
            // fake-claude, its sleeping child's.
            script.push_str(&format!(
                "echo $$ > {}\nexport FAKE_CLAUDE_AUTH_SLEEP=600\nexport FAKE_CLAUDE_AUTH_CHILD_PID_FILE={}\n",
                sh_quoted(&records.join("leader-pid")),
                sh_quoted(&records.join("child-pid")),
            ));
        }
        script.push_str(&format!(
            "exec {} \"$@\"",
            sh_quoted(Path::new(FAKE_CLAUDE))
        ));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        Ok(smithagents_test_support::shell_script(
            &bin.join("claude"),
            &script,
        ))
    }

    /// An open agent of `program` in a repository of its own (a plain
    /// folder that is not there: nothing runs in it).
    async fn open_agent(store: &Store, program: AgentProgram) -> Result<AgentId, String> {
        let repo = Repo {
            id: RepoId::new(),
            path: "/path/to/repo".into(),
            source_control: None,
            created_at: Utc::now(),
        };
        store.insert_repo(&repo).await.map_err(|e| e.to_string())?;
        let agent = Agent {
            id: AgentId::new(),
            name: format!("{}-open", program.adapter()),
            color: palette()[0],
            repo_id: repo.id,
            worktree_path: "/path/to/repo".into(),
            branch: None,
            harness_session_id: None,
            state: AgentState::Working,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: None,
            program,
            isolation: Isolation::Folder,
            delivery: None,
            sandbox: None,
        };
        store
            .insert_agent(&agent)
            .await
            .map_err(|e| e.to_string())?;
        Ok(agent.id)
    }

    /// Each run of `claude auth`, its arguments joined by spaces.
    fn auth_log(&self) -> Vec<String> {
        fs::read_to_string(self.records.join("auth.log"))
            .map(|log| log.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The `CLAUDE_CONFIG_DIR` of each run of `claude auth` (`-` for none).
    fn auth_folders(&self) -> Vec<String> {
        fs::read_to_string(self.records.join("auth-folders"))
            .map(|log| log.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    fn hold_file(&self) -> PathBuf {
        self.records.join("hold")
    }

    async fn row(&self, id: &str) -> SignIn {
        let overview = self.svc.overview().await;
        overview
            .sign_ins
            .into_iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    }

    /// Waits, at most 30 s, for `ready`: the stand-ins wait on files, this
    /// polls their records.
    async fn until(&self, what: &str, ready: impl Fn(&Fx) -> bool) {
        for _ in 0..1500 {
            if ready(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never: {what} ({:?})", self.dir.path().file_name());
    }
}

#[tokio::test]
async fn the_overview_of_a_daemon_lists_claude_code_the_vault_and_github() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let o = fx.svc.overview().await;
    assert_eq!(o.interval_mins, Some(15));
    let ids: Vec<&str> = o.sign_ins.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "agents:claude_code",
            "provider:fake-vault",
            "plugin:github-like"
        ]
    );
    assert_eq!(o.sign_ins[0].state, SignInState::Unchecked);
    assert!(fx.auth_log().is_empty(), "a GET runs nothing");
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let claude = fx.row("agents:claude_code").await;
    assert_eq!(
        (claude.state, claude.message.as_deref()),
        (
            SignInState::SignedIn,
            Some("Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.")
        )
    );
    let account = claude
        .agents
        .as_ref()
        .and_then(|agents| agents.account.clone())
        .unwrap_or_else(|| panic!("no account"));
    assert_eq!(account.email.as_deref(), Some("owner@example.com"));
    // The overview is the one answer that holds the account; the log test
    // below relies on the check having read the organization.
    assert_eq!(account.organization.as_deref(), Some("Example Org"));
    assert_eq!(fx.auth_log(), ["auth status --json"]);
}

#[tokio::test]
async fn a_gone_assignment_runs_no_check_and_reads_signed_out_with_the_gone_sentence() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let row = fx.row("agents:claude_code").await;
    assert_eq!(row.state, SignInState::SignedOut);
    assert_eq!(row.message.as_deref(), Some(GONE));
    assert!(row.checked_at.is_some(), "the check ended");
    assert!(fx.auth_log().is_empty(), "{:?}", fx.auth_log());
}

#[tokio::test]
async fn an_unusable_secrets_file_holds_a_secrets_row_and_the_sentence_names_the_file() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    // The file cannot be read, so no program has a variable: the assignment
    // reads gone, and nothing can run. Holding is right.
    fx.replace_secrets("this is [not toml\n");
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let row = fx.row("agents:claude_code").await;
    assert_eq!(row.state, SignInState::SignedOut);
    assert_eq!(row.message.as_deref(), Some(GONE));
    assert_eq!(fx.held_as(), Some((HoldReason::Gone, true)));
    assert!(fx.auth_log().is_empty(), "no `claude` ran");
}

#[tokio::test]
async fn an_unassigned_machine_row_the_check_finds_signed_out_has_no_hold() {
    let fx = must(
        Fx::start(Opts {
            auth_exit: Some(1),
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let row = fx.row("agents:claude_code").await;
    assert_eq!(row.state, SignInState::SignedOut);
    let agents = row.agents.unwrap_or_else(|| panic!("no agents part"));
    assert!(agents.hold.is_none(), "{:?}", agents.hold);
    assert!(
        fx.programs.hold_record(AgentProgram::ClaudeCode).is_none(),
        "the program holds nothing: the row only says what it found"
    );
}

/// The names of the variables the last `claude auth status` ran with.
fn auth_env_names(fx: &Fx) -> Vec<String> {
    fs::read_to_string(fx.records.join("auth-env-names"))
        .map(|names| names.lines().map(str::to_owned).collect())
        .unwrap_or_else(|e| panic!("the stand-in's names file: {e}"))
}

#[tokio::test]
async fn a_check_under_own_folder_runs_auth_status_with_the_folder() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let names = auth_env_names(&fx);
    assert!(names.iter().any(|n| n == "CLAUDE_CONFIG_DIR"), "{names:?}");
    assert!(!names.iter().any(|n| n == "ANTHROPIC_API_KEY"), "{names:?}");
    // The daemon made its own folder, private; nothing is read in it.
    let own = fx.home.join("claude-config");
    let mode = must(fs::metadata(&own), "the own folder")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    assert_eq!(must(fs::read_dir(&own), "reading the folder").count(), 0);
    let claude = fx.row("agents:claude_code").await;
    assert_eq!(claude.state, SignInState::SignedIn);

    // With `machine`, the same check has no folder variable and makes none.
    let machine = must(Fx::start(Opts::default()).await, "the fixture");
    must(
        machine.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let names = auth_env_names(&machine);
    assert!(!names.iter().any(|n| n == "CLAUDE_CONFIG_DIR"), "{names:?}");
    assert!(!machine.home.join("claude-config").exists());
}

/// What the stand-in prints when it is signed in, naming `folder`.
fn status_in(folder: &Path) -> String {
    format!(
        r#"{{"loggedIn":true,"authMethod":"claude.ai","configDirectory":"{}"}}"#,
        folder.display()
    )
}

#[tokio::test]
async fn an_own_folder_check_holds_another_folder_by_default_and_the_options_say_otherwise() {
    let other_folder =
        "Claude Code, run as the agents, uses another configuration folder than this daemon's own.";
    let not_matched = "This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read.";
    for (hold_on_other_folder, state, message) in [
        (true, SignInState::OtherSignIn, other_folder),
        (false, SignInState::Unknown, not_matched),
    ] {
        let fx = must(
            Fx::start(Opts {
                own_folder: true,
                options: SignInOptions {
                    hold_on_other_folder,
                    ..SignInOptions::default()
                },
                ..Opts::default()
            })
            .await,
            "the fixture",
        );
        let elsewhere = fx.dir.path().join("elsewhere");
        must(fs::create_dir(&elsewhere), "the other folder");
        let status = fx.records.join("status.json");
        must(fs::write(&status, status_in(&elsewhere)), "the answer");
        must(
            fx.svc.check_now(Some("agents:claude_code")).await,
            "the check",
        );
        let claude = fx.row("agents:claude_code").await;
        assert_eq!(
            (claude.state, claude.message.as_deref()),
            (state, Some(message)),
            "hold_on_other_folder {hold_on_other_folder}"
        );
        // The daemon's own folder, spelled as it is on disk, is the folder.
        must(
            fs::write(&status, status_in(&fx.home.join("claude-config"))),
            "the answer",
        );
        must(
            fx.svc.check_now(Some("agents:claude_code")).await,
            "the check",
        );
        assert_eq!(
            fx.row("agents:claude_code").await.state,
            SignInState::SignedIn
        );
    }
}

#[tokio::test]
async fn two_check_nows_of_a_daemon_run_auth_status_once() {
    let fx = must(
        Fx::start(Opts {
            hold: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let first = tokio::spawn({
        let svc = fx.svc.clone();
        async move { svc.check_now(Some("agents:claude_code")).await }
    });
    fx.until("the held check runs", |fx| fx.auth_log().len() == 1)
        .await;
    let second = tokio::spawn({
        let svc = fx.svc.clone();
        async move { svc.check_now(None).await }
    });
    // `check_now` takes every row's future, joined or new, before any is
    // awaited, so the vault's `status` running means the second has joined
    // Claude Code's held check.
    fx.until("the vault's status runs", |fx| !fx.vault.calls().is_empty())
        .await;
    must(fs::remove_file(fx.hold_file()), "releasing the hold");
    assert!(must(first.await, "the first").is_ok());
    assert!(must(second.await, "the second").is_ok());
    assert_eq!(fx.auth_log(), ["auth status --json"]);
}

#[tokio::test]
async fn an_agent_of_codex_adds_a_row_that_says_the_daemon_cannot_run_it() {
    let fx = must(
        Fx::start(Opts {
            codex_agent: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let codex = fx.row("agents:codex").await;
    assert_eq!(
        (codex.state, codex.message.as_deref()),
        (
            SignInState::Unknown,
            Some("This daemon cannot run Codex yet.")
        )
    );
    must(fx.svc.check_now(Some("agents:codex")).await, "the check");
    assert!(fx.auth_log().is_empty());
}

#[tokio::test]
async fn the_vault_s_row_is_signed_out_by_its_check() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    fx.vault.set("signed-out", "");
    must(
        fx.svc.check_now(Some("provider:fake-vault")).await,
        "the check",
    );
    let row = fx.row("provider:fake-vault").await;
    assert_eq!(
        (row.state, row.message.as_deref()),
        (SignInState::SignedOut, Some("Fake Vault is not signed in"))
    );
    assert_eq!(fx.vault.calls(), ["status"]);
}

#[tokio::test]
async fn a_row_whose_env_secret_does_not_resolve_answers_before_its_check_runs() {
    let fx = must(
        Fx::start(Opts {
            no_config: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    must(
        fx.svc.check_now(Some("provider:fake-vault")).await,
        "the check",
    );
    let row = fx.row("provider:fake-vault").await;
    assert_eq!(row.state, SignInState::Unknown);
    // The check's own sentence: a provider with a declared check reads
    // `unchecked` from its secrets, which says nothing, so the check wins.
    assert_eq!(
        row.message.as_deref(),
        Some("Fake Vault is not set up: nothing is configured for it")
    );
    assert!(
        fx.vault.calls().is_empty(),
        "the declared check never ran: {:?}",
        fx.vault.calls()
    );
}

#[tokio::test]
async fn a_check_is_logged_by_its_row_and_one_word_and_nothing_it_read() {
    // A vault of its own id, so no other test's line can be mistaken for
    // this one's: the lines are searched by that row's id.
    let fx = must(
        Fx::start(Opts {
            vault_id: Some("logtest-vault"),
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    for _ in 0..2 {
        must(
            fx.svc.check_now(Some("provider:logtest-vault")).await,
            "the check",
        );
    }
    // Claude Code's check reads the account (`Example Org`) in this fixture,
    // so its absence from the log below is about something read.
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    let said = logs().lines_with(&["provider:logtest-vault", "end=checked"]);
    assert!(
        said.iter().any(|line| line.contains("INFO")),
        "a new end is said at info: {said:?}"
    );
    assert!(
        said.iter().any(|line| line.contains("DEBUG")),
        "the same end again at debug: {said:?}"
    );
    let all = logs().text();
    for secret in [
        "owner@example.com",
        "Example Org",
        "LEAK-5ecret",
        "Not assigned",
    ] {
        assert!(!all.contains(secret), "the log holds {secret}");
    }
}

/// Whether the process still runs: a process that has ended but is not yet
/// reaped does not, it is looked at without reaping it.
fn pid_alive(pid: u32) -> bool {
    use rustix::process::{test_kill_process, waitid, Pid, WaitId, WaitIdOptions};
    let pid = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .unwrap_or_else(|| panic!("{pid} is not a pid"));
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), peek) {
        Ok(ended) => ended.is_none(),
        // Not a child of this process: one the check's program started.
        Err(_) => test_kill_process(pid).is_ok(),
    }
}

impl Fx {
    /// The pid a stand-in wrote to the records, once it has.
    fn pid(&self, file: &str) -> Option<u32> {
        let text = fs::read_to_string(self.records.join(file)).ok()?;
        text.trim().parse().ok()
    }
}

#[tokio::test]
async fn shutdown_kills_what_a_check_started() {
    // A real process runs, so this waits on real time: the pids are
    // polled for, up to 30 s. The start's check of Claude Code runs the
    // stand-in, which starts a sleeping child of its own and waits for it.
    let fx = must(
        Fx::start(Opts {
            child: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let handle = fx.svc.start(&fx.bus);
    fx.until("the check started its child", |fx| {
        fx.pid("leader-pid").is_some() && fx.pid("child-pid").is_some()
    })
    .await;
    let pids: Vec<u32> = ["leader-pid", "child-pid"]
        .iter()
        .filter_map(|file| fx.pid(file))
        .collect();
    assert_eq!(pids.len(), 2);
    assert!(
        pids.iter().all(|pid| pid_alive(*pid)),
        "the check and its child run before the shutdown"
    );
    must(
        tokio::time::timeout(Duration::from_secs(30), handle.shutdown()).await,
        "shutdown with a check running",
    );
    // The check's process and the child it started: only killing the whole
    // group ends the child.
    for pid in pids {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while pid_alive(pid) {
            assert!(
                std::time::Instant::now() < deadline,
                "the process {pid} outlived the service"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    assert!(
        !fx.row("agents:claude_code").await.checking,
        "no row is left checking"
    );
}

const TOKEN: &str = "test-token-123";

impl Fx {
    /// A router over the daemon's routes, holding this fixture's service
    /// (built as `route_tokens.rs`' `state` builds one).
    fn router(&self) -> Result<Router, String> {
        self.router_with(None, None)
    }

    /// [`Self::router`] with the agent service given a program status and an
    /// environment source: what a daemon connects, and what the routes of
    /// the agents then ask.
    fn router_with(
        &self,
        programs: Option<ProgramService>,
        agent_env: Option<Arc<dyn AgentEnvSource>>,
    ) -> Result<Router, String> {
        let paths = Paths {
            home: self.home.clone(),
        };
        let (bus, store) = (self.bus.clone(), self.store.clone());
        let (deltas, tasks) = (DeltaHub::new(), TaskScope::new());
        let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
        let harness = FakeHarness::scripted(vec![]);
        let service = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: deltas.clone(),
            harness: Arc::new(harness.clone()),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: tasks.clone(),
            repo_coord: repo_coord.clone(),
            limits: None,
            programs,
            agent_env,
        });
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness: Arc::new(harness),
            agents: service.clone(),
            paths: paths.clone(),
            kicker: None,
            tasks: tasks.clone(),
        });
        let feedback = FeedbackService::new(
            store.clone(),
            intents.clone(),
            service.clone(),
            repo_coord,
            self.manager.clone(),
            paths,
            tasks.clone(),
        );
        Ok(router(AppState {
            service,
            intents,
            feedback,
            bus,
            deltas,
            store,
            plugins: self.manager.clone(),
            secrets: self.secrets.clone(),
            limits: None,
            programs: None,
            sign_ins: Some(self.svc.clone()),
            monitors: None,
            tasks,
            token: Arc::from(TOKEN),
            instance_id: Arc::from("0123456789abcdef"),
            ws_clients: Arc::new(AtomicUsize::new(0)),
            started_at: Instant::now(),
        }))
    }

    /// Waits, at most 30 s, for the row `id` to satisfy `ready`.
    async fn until_row(&self, id: &str, what: &str, ready: impl Fn(&SignIn) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let row = self.row(id).await;
            if ready(&row) {
                return;
            }
            assert!(Instant::now() < deadline, "never: {what}: {row:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits for the first end of the vault's check: the row has left
    /// `unchecked` and the vault was run.
    async fn until_checked(&self, id: &str) {
        self.until_row(id, "the row was checked", |row| {
            !row.checking && row.state != SignInState::Unchecked && row.checked_at.is_some()
        })
        .await;
        assert!(!self.vault.calls().is_empty(), "the vault was run");
    }

    /// Waits for the row `id` to end a check in `state`.
    async fn until_state(&self, id: &str, state: SignInState) {
        self.until_row(id, "the row ended in the state", |row| {
            !row.checking && row.state == state
        })
        .await;
    }

    /// Each run of the fake `gh`, its arguments joined by spaces.
    fn gh_calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("gh").join("calls.log"))
            .map(|log| log.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The bytes of the store's four files (the state database, the plugin
    /// cache and the `-wal` file of each), by path; one not there is skipped.
    fn database_files(&self) -> Vec<(String, Vec<u8>)> {
        ["smithagents.db", "smithagents-cache.db"]
            .iter()
            .flat_map(|name| [name.to_string(), format!("{name}-wal")])
            .filter_map(|name| {
                let path = self.home.join(name);
                let bytes = fs::read(&path).ok()?;
                Some((path.display().to_string(), bytes))
            })
            .collect()
    }
}

/// What `app` answers `method path` with the token and `body`: the status
/// and the body as text.
async fn call(app: &Router, method: Method, path: &str, body: Value) -> (u16, String) {
    let request = Request::builder()
        .method(method.clone())
        .uri(path)
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        });
    let request = must(request, "the request");
    let answer = tokio::time::timeout(Duration::from_secs(10), app.clone().oneshot(request))
        .await
        .unwrap_or_else(|_| panic!("{method} {path} was not answered"));
    let answer = must(answer, "the answer");
    let status = answer.status().as_u16();
    let bytes = must(answer.into_body().collect().await, "the body").to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// The events a subscription holds: its backlog, then what came live.
fn heard(subscription: smithagents_server::events::Subscription) -> String {
    let mut seen = subscription.backlog;
    let mut live = subscription.live;
    loop {
        match live.try_recv() {
            Ok(event) => seen.push(event),
            Err(TryRecvError::Lagged(missed)) => panic!("the subscriber missed {missed} events"),
            Err(_) => break,
        }
    }
    must(serde_json::to_string(&seen), "the events as text")
}

#[tokio::test]
async fn a_plugin_s_check_never_signs_in_and_nothing_it_printed_leaves_the_service() {
    // fake-vault's `fail` control file: it prints LEAK-vault-stdout and
    // LEAK-vault-stderr and exits 1 on the first check; then `signed-out`
    // (exit 4) on the second. A vault of its own id, so no other test's line
    // of the shared log can be mistaken for this one's.
    let id = "provider:leak-vault";
    let fx = must(
        Fx::start(Opts {
            vault_id: Some("leak-vault"),
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let app = must(fx.router(), "the router");
    let events = must(fx.bus.subscribe(Some(0)), "the subscription");
    fx.vault.set("fail", "");
    assert_eq!(
        call(&app, Method::POST, "/v1/sign-ins/check", json!({}))
            .await
            .0,
        202
    );
    fx.until_checked(id).await;
    fx.vault.clear("fail");
    fx.vault.set("signed-out", "");
    assert_eq!(
        call(&app, Method::POST, "/v1/sign-ins/check", json!({"id": id}))
            .await
            .0,
        202
    );
    fx.until_state(id, SignInState::SignedOut).await;
    // The service is not started, so the first request ran every row's check
    // once: wait for Claude Code's and the GitHub-like row's to end too,
    // before anything is read.
    fx.until_row("agents:claude_code", "Claude Code was checked", |row| {
        !row.checking && row.state == SignInState::SignedIn
    })
    .await;
    fx.until_row(
        "plugin:github-like",
        "the GitHub-like row was checked",
        |row| !row.checking && row.state != SignInState::Unchecked,
    )
    .await;

    let get = call(&app, Method::GET, "/v1/sign-ins", Value::Null).await.1;
    let sent = heard(events);
    let log = logs().text();
    let databases: Vec<(String, String)> = fx
        .database_files()
        .into_iter()
        .map(|(path, bytes)| (path, String::from_utf8_lossy(&bytes).into_owned()))
        .collect();
    assert!(
        databases
            .iter()
            .any(|(path, _)| path.ends_with("smithagents.db")),
        "{:?}",
        databases.iter().map(|(path, _)| path).collect::<Vec<_>>()
    );
    for marker in ["LEAK-vault-stdout", "LEAK-vault-stderr", "LEAK-5ecret"] {
        assert!(!get.contains(marker), "{marker} is in the answer");
        assert!(!sent.contains(marker), "{marker} is in an event");
        assert!(!log.contains(marker), "{marker} is in the log:\n{log}");
        for (path, text) in &databases {
            assert!(!text.contains(marker), "{marker} is in {path}");
        }
    }
    // Claude Code's account is in the answer and nowhere else.
    assert!(get.contains("owner@example.com"), "{get}");
    assert!(
        !sent.contains("owner@example.com"),
        "the email is in an event"
    );
    assert!(
        !log.contains("owner@example.com"),
        "the email is in the log"
    );
    for (path, text) in &databases {
        assert!(
            !text.contains("owner@example.com"),
            "the email is in {path}"
        );
    }
    // The log says of each end the row and one word. A failed run is
    // `exit status 1`, at warn; the vault's own signed-out exit (4) is a
    // reading, an end with nothing wrong, so it is `checked`, at info.
    let said = |end: &str| logs().lines_with(&[id, end]);
    assert!(
        said("end=exit status 1").iter().any(|l| l.contains("WARN")),
        "{log}"
    );
    assert!(
        said("end=checked").iter().any(|l| l.contains("INFO")),
        "{log}"
    );
    fx.assert_nothing_signed_in();
}

impl Fx {
    /// The stand-ins were only asked for a state: the vault never `login` or
    /// `logout`, the fake `gh` never `auth login` or `auth logout`, and
    /// Claude Code's `auth` only `status --json`.
    fn assert_nothing_signed_in(&self) {
        let calls = self.vault.calls();
        assert!(
            !calls
                .iter()
                .any(|c| c.contains("login") || c.contains("logout")),
            "{calls:?}"
        );
        let gh = self.gh_calls();
        assert!(
            gh.iter().any(|c| c == "auth token"),
            "the GitHub-like row was checked: {gh:?}"
        );
        assert!(
            !gh.iter()
                .any(|c| c.starts_with("auth login") || c.starts_with("auth logout")),
            "{gh:?}"
        );
        let asked = self.auth_log();
        assert!(
            !asked.is_empty() && asked.iter().all(|line| line == "auth status --json"),
            "{asked:?}"
        );
    }

    /// The stored record.
    async fn stored_record(&self) -> Value {
        let stored = must(
            self.store.get_setting::<Value>("sign_ins").await,
            "the record is read",
        );
        stored.unwrap_or_else(|| panic!("no record is stored"))
    }

    /// Another start over the same store and plugins: sources of its own
    /// over a program service that keeps its holds in the store.
    async fn restarted(&self) -> DaemonSources {
        self.sources_over(Holds::Kept).await
    }

    /// Sources over the same store and plugins and a program service that
    /// keeps its holds as `holds` says.
    async fn sources_over(&self, holds: Holds) -> DaemonSources {
        let programs = must(
            Fx::programs(&self.manager, &self.store, self.dir.path(), holds).await,
            "the program service",
        );
        DaemonSources::new(
            self.store.clone(),
            self.secrets.clone(),
            self.manager.clone(),
            programs,
            self.home.clone(),
        )
    }
}

#[tokio::test]
async fn a_version_1_record_is_upgraded_at_load_and_its_hold_is_in_the_store() {
    let fx = must(
        Fx::start(Opts {
            v1_record: true,
            holds: Holds::Kept,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    // The first read of the record is the service's first answer.
    assert_eq!(fx.svc.overview().await.interval_mins, Some(30));
    let stored = fx.stored_record().await;
    assert_eq!(stored["version"], 2);
    assert_eq!(
        stored["agents"]["claude_code"],
        json!({"choice": "secrets", "label": "API (work)", "assigned_on": "2026-11-29"})
    );
    assert!(stored.get("hold").is_none(), "{stored}");
    let holds = must(fx.store.program_holds().await, "the holds");
    assert_eq!(holds.len(), 1, "{holds:?}");
    let (program, hold) = &holds[0];
    assert_eq!(*program, AgentProgram::ClaudeCode);
    assert_eq!(hold.reason.word(), "refused");
    assert_eq!(hold.under, None);
    // A second start changes nothing.
    let again = fx.restarted().await.load().await;
    assert_eq!(again.version, 2);
    assert_eq!(fx.stored_record().await, stored);
    assert_eq!(must(fx.store.program_holds().await, "the holds"), holds);
}

#[tokio::test]
async fn a_version_1_record_stays_version_1_while_its_hold_cannot_be_kept() {
    let fx = must(
        Fx::start(Opts {
            v1_record: true,
            holds: Holds::Broken,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    assert_eq!(fx.svc.overview().await.interval_mins, Some(30));
    let stored = fx.stored_record().await;
    assert_eq!(stored["version"], 1, "{stored}");
    assert_eq!(stored["hold"]["reason"], "refused");
    // A start whose holds cannot be written: the record in memory answers the
    // stored choice, and no save of the run can drop the hold.
    let broken = fx.sources_over(Holds::Broken).await;
    let mut record = broken.load().await;
    assert_eq!(
        record.assignment(AgentProgram::ClaudeCode).choice,
        SignInChoice::Secrets
    );
    record.interval_mins = Some(60);
    record.set_assignment(
        AgentProgram::ClaudeCode,
        &Assignment {
            choice: SignInChoice::Machine,
            label: None,
            assigned_on: None,
        },
    );
    assert!(broken.save(&record).await.is_err());
    assert_eq!(fx.stored_record().await, stored);
    // The next start tries again, and this time the hold is kept.
    let again = fx.restarted().await.load().await;
    assert_eq!(again.version, 2);
    assert_eq!(fx.stored_record().await["version"], 2);
    assert_eq!(must(fx.store.program_holds().await, "the holds").len(), 1);
}

#[tokio::test]
async fn a_save_refused_for_an_older_hold_is_allowed_once_a_later_run_keeps_it_and_the_record() {
    let fx = must(
        Fx::start(Opts {
            v1_record: true,
            holds: Holds::Kept,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let mut conn = must(
        SqliteConnectOptions::new()
            .filename(fx.home.join("smithagents.db"))
            .connect()
            .await,
        "a connection to the daemon's database",
    );
    // The database turns every hold down: the first run cannot keep the
    // older record's hold, so it refuses every save.
    must(
        sqlx::query(
            "CREATE TRIGGER refuse_holds BEFORE INSERT ON program_holds \
             BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
        )
        .execute(&mut conn)
        .await,
        "the fixture",
    );
    let sources = fx.sources_over(Holds::Kept).await;
    let record = sources.load().await;
    assert_eq!(fx.stored_record().await["version"], 1);
    assert!(sources.save(&record).await.is_err(), "refused at first");
    // A later run (two first reads race at the start) keeps the hold and
    // saves version 2: the record is stored, so no save is refused any more.
    must(
        sqlx::query("DROP TRIGGER refuse_holds")
            .execute(&mut conn)
            .await,
        "the fixture",
    );
    let again = sources.load().await;
    assert_eq!(fx.stored_record().await["version"], 2);
    must(
        sources.save(&again).await,
        "a save after the record is kept",
    );
}

#[tokio::test]
async fn a_legacy_hold_never_replaces_a_hold_that_stands() {
    let fx = must(
        Fx::start(Opts {
            v1_record: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let programs = must(
        Fx::programs(&fx.manager, &fx.store, fx.dir.path(), Holds::Kept).await,
        "the program service",
    );
    must(
        programs
            .set_hold(AgentProgram::ClaudeCode, HoldReason::Limit, None, None)
            .await,
        "the standing hold",
    );
    let sources = DaemonSources::new(
        fx.store.clone(),
        fx.secrets.clone(),
        fx.manager.clone(),
        programs,
        fx.home.clone(),
    );
    assert_eq!(sources.load().await.version, 2);
    let holds = must(fx.store.program_holds().await, "the holds");
    assert_eq!(holds.len(), 1, "{holds:?}");
    assert_eq!(holds[0].1.reason, HoldReason::Limit);
    assert_eq!(fx.stored_record().await["version"], 2);
}

// ------------------------------------------- the agents' environment source

/// What the service says of an assignment that is gone.
const GONE: &str = "the sign-in assigned to Claude Code cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";

impl Fx {
    /// Replaces `secrets.toml` with the vault's own secret and an
    /// `[agent_env]` of `variables`, each a command that prints its value (as
    /// an editor that saves to a new file and renames it does).
    fn set_agent_env(&self, variables: &[(&str, &str)]) {
        let mut text = CONFIG.to_owned();
        if !variables.is_empty() {
            text.push_str("\n[agent_env]\n");
            for (name, value) in variables {
                text.push_str(&format!(
                    "{name} = {{ command = [\"sh\", \"-c\", \"echo {value}\"] }}\n"
                ));
            }
        }
        self.replace_secrets(&text);
    }

    /// Replaces `secrets.toml` with `text`, as an editor that saves to a new
    /// file and renames it does.
    fn replace_secrets(&self, text: &str) {
        let (new, file) = (
            self.home.join("secrets.toml.new"),
            self.home.join("secrets.toml"),
        );
        must(fs::write(&new, text), "the new secrets.toml");
        must(
            fs::set_permissions(&new, fs::Permissions::from_mode(0o600)),
            "its mode",
        );
        must(fs::rename(&new, &file), "the rename");
    }

    /// The environment the service gives a start of `program`, which must
    /// resolve.
    async fn env_of(&self, program: AgentProgram) -> AgentEnv {
        let asked = self.svc.agent_env_checked(program, &|_| false).await;
        asked.unwrap_or_else(|e| panic!("no environment for {program:?}: {e:?}"))
    }

    /// The names the stand-in `claude` is run with, given `env`, over a
    /// daemon whose own environment is `daemon` (and a `PATH`): what
    /// `set_agent_env` builds for a process of the agents.
    async fn names_the_stand_in_sees(
        &self,
        env: &AgentEnv,
        daemon: &[(&str, &str)],
    ) -> Vec<String> {
        let mut snapshot: Vec<(OsString, OsString)> = vec![("PATH".into(), "/usr/bin:/bin".into())];
        snapshot.extend(
            daemon
                .iter()
                .map(|(name, value)| (OsString::from(*name), OsString::from(*value))),
        );
        let run = run_auth_status_from(
            &self.dir.path().join("bin").join("claude"),
            snapshot,
            env,
            &self.programs.rules(),
            &[],
            &self.home,
            CHECK_TIMEOUT,
        )
        .await;
        assert!(matches!(run, StatusRun::Exited { code: 0, .. }), "{run:?}");
        auth_env_names(self)
    }

    /// The answer of `POST /v1/agents/{id}/messages` over an agent service
    /// that has this fixture's program service and the sign-in service as
    /// its environment: the status and the answer's `error` and `message`.
    async fn message_answer(&self, agent: AgentId) -> (u16, String, String) {
        self.message_answer_over(agent, &self.programs, &self.svc)
            .await
    }

    /// [`Self::message_answer`] over the given program service and sign-in
    /// service: a daemon that was started again.
    async fn message_answer_over(
        &self,
        agent: AgentId,
        programs: &ProgramService,
        svc: &SignInService,
    ) -> (u16, String, String) {
        let source: Arc<dyn AgentEnvSource> = Arc::new(svc.clone());
        let app = must(
            self.router_with(Some(programs.clone()), Some(source)),
            "the router",
        );
        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/v1/agents/{agent}/messages"),
            json!({"text": "hello"}),
        )
        .await;
        let body: Value = must(serde_json::from_str(&body), "the answer");
        let word = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
        (status, word("error"), word("message"))
    }
}

fn mode_of(path: &Path) -> u32 {
    let meta = must(fs::metadata(path), "the folder");
    meta.permissions().mode() & 0o777
}

#[tokio::test]
async fn an_own_folder_agent_gets_its_folder_and_never_the_daemons_own_variables() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            codex_own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let daemon = [
        ("ANTHROPIC_API_KEY", "daemon-5ecret"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "daemon-tok"),
    ];
    let env = fx.env_of(AgentProgram::ClaudeCode).await;
    let folder = fx.home.join("claude-config");
    assert_eq!(
        env.get("CLAUDE_CONFIG_DIR").map(Secret::expose),
        folder.to_str()
    );
    let seen = fx.names_the_stand_in_sees(&env, &daemon).await;
    assert!(
        seen.iter().any(|name| name == "CLAUDE_CONFIG_DIR"),
        "{seen:?}"
    );
    for gone in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"] {
        assert!(!seen.iter().any(|name| name == gone), "{gone}: {seen:?}");
    }
    assert_eq!(mode_of(&folder), 0o700);
    // Codex: the rule of the embedded `codex.toml` gives its folder variable.
    let codex = fx.env_of(AgentProgram::Codex).await;
    assert_eq!(
        codex.get("CODEX_HOME").map(Secret::expose),
        fx.home.join("codex-home").to_str()
    );
    assert!(codex.get("CLAUDE_CONFIG_DIR").is_none());
    assert_eq!(mode_of(&fx.home.join("codex-home")), 0o700);
}

#[tokio::test]
async fn an_own_folder_that_cannot_be_made_is_an_unresolved_environment_that_names_no_path() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    must(
        fs::write(fx.home.join("claude-config"), b"x"),
        "a file in its place",
    );
    let refused = fx
        .svc
        .agent_env_checked(AgentProgram::ClaudeCode, &|_| false)
        .await;
    assert_eq!(
        refused.unwrap_err(),
        EnvRefusal::Unresolved("This daemon's sign-in folder could not be made.".into())
    );
}

// The sign-in service is the daemon's source for every agent, a container
// agent's push included: `[container_git]`'s token and its host reach a
// container through it as the secrets service gives them, whatever the
// sign-in choice (B4's push credential is no sign-in of the program).
#[tokio::test]
async fn container_git_reaches_the_container_through_the_sign_in_service() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    fx.replace_secrets(&format!(
        "{CONFIG}\n[container_git]\n\
         token = {{ command = [\"sh\", \"-c\", \"echo sa-push-61c0\"] }}\n\
         host = \"Example.Invalid\"\n"
    ));
    assert_eq!(
        fx.svc.container_git_host().await.as_deref(),
        Some("example.invalid")
    );
    let credential = must(fx.svc.container_git().await, "the push credential");
    let credential = must(credential.ok_or("none"), "a push credential");
    let secrets = must(fx.secrets.container_git().await, "the secrets service's");
    let secrets = must(secrets.ok_or("none"), "the secrets service's credential");
    assert_eq!(
        (
            credential.user.as_str(),
            credential.host.as_str(),
            credential.token.expose()
        ),
        (secrets.user.as_str(), "example.invalid", "sa-push-61c0")
    );
}

#[tokio::test]
async fn a_removed_pointer_refuses_the_next_message_with_the_gone_sentence_before_any_check() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let agent = must(
        Fx::open_agent(&fx.store, AgentProgram::ClaudeCode).await,
        "an open agent",
    );
    assert!(
        fx.programs.hold_record(AgentProgram::ClaudeCode).is_none(),
        "no hold stands: the message meets the guard before anything holds"
    );
    // A message answers 409 `program_held`, never `agent_env_unresolved`.
    let (status, code, message) = fx.message_answer(agent).await;
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (409, "program_held", GONE)
    );
    let held = must(
        fx.programs
            .hold_record(AgentProgram::ClaudeCode)
            .ok_or("no hold"),
        "the hold",
    );
    assert_eq!((held.reason, held.owned()), (HoldReason::Gone, true));
    assert!(fx.auth_log().is_empty(), "no `claude` ran for it");
    // The refusal is logged as a refusal for a hold, by its class and the
    // agent, never as the environment's and never with its sentence.
    let said = logs().lines_with(&[&format!("agent_id={agent}")]);
    assert!(
        said.iter()
            .any(|line| line.contains("WARN") && line.contains("the program is held")),
        "{said:?}"
    );
    assert!(
        said.iter()
            .all(|line| !line.contains("found in Secrets") && !line.contains("environment")),
        "{said:?}"
    );
    // The same refusal in the two forms a source is asked in.
    let direct = fx
        .svc
        .agent_env_checked(AgentProgram::ClaudeCode, &|_| false)
        .await;
    assert_eq!(direct.unwrap_err(), EnvRefusal::Held(GONE.into()));
    let older = fx
        .svc
        .agent_env_for(AgentProgram::ClaudeCode, &|_| false)
        .await;
    assert_eq!(older.unwrap_err(), GONE, "never the machine's sign-in");
    // A pointer comes back.
    fx.set_agent_env(&[("CLAUDE_CODE_OAUTH_TOKEN", "tok-5ecret")]);
    let env = fx.env_of(AgentProgram::ClaudeCode).await;
    assert_eq!(
        env.get("CLAUDE_CODE_OAUTH_TOKEN").map(Secret::expose),
        Some("tok-5ecret")
    );
}

#[tokio::test]
async fn the_gone_guard_leaves_a_limit_hold_alone_and_still_refuses() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let later = Utc::now() + chrono::TimeDelta::hours(1);
    // E1's two reasons the guard keeps: a limit and runs that failed.
    for reason in [HoldReason::Limit, HoldReason::Failing] {
        must(
            fx.programs
                .set_hold(AgentProgram::ClaudeCode, reason, Some(later), None)
                .await,
            "E1's hold",
        );
        let refused = fx
            .svc
            .agent_env_checked(AgentProgram::ClaudeCode, &|_| false)
            .await;
        assert!(
            matches!(refused, Err(EnvRefusal::Held(_))),
            "{reason:?}: {refused:?}"
        );
        let held = must(
            fx.programs
                .hold_record(AgentProgram::ClaudeCode)
                .ok_or("no hold"),
            "the hold",
        );
        assert_eq!(held.reason, reason);
    }
}

#[tokio::test]
async fn the_source_delegates_what_it_does_not_know_to_the_secrets_service() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            secrets_choice: false,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    fx.set_agent_env(&[("MY_OWN_VARIABLE", "plain")]);
    let everything = must(fx.svc.agent_env().await, "the whole environment");
    let except = must(
        fx.svc.agent_env_except(&|name| name == "NOPE").await,
        "the environment except one",
    );
    for env in [everything, except] {
        assert_eq!(
            env.get("MY_OWN_VARIABLE").map(Secret::expose),
            Some("plain")
        );
        assert!(
            env.get("CLAUDE_CONFIG_DIR").is_none(),
            "no program asked: no folder, no gone"
        );
    }
    assert!(fx.programs.hold_record(AgentProgram::ClaudeCode).is_none());
}

#[tokio::test]
async fn a_check_made_before_the_pointer_was_removed_reads_the_gone_state_not_the_stale_check() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    fx.set_agent_env(&[("CLAUDE_CODE_OAUTH_TOKEN", "tok-5ecret")]);
    must(
        fs::write(
            fx.records.join("status.json"),
            r#"{"authMethod":"oauth_token"}"#,
        ),
        "the answer of the stand-in",
    );
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    assert_eq!(
        fx.row("agents:claude_code").await.state,
        SignInState::SignedIn
    );
    // The pointer is removed; no hold has been set yet and no check has run.
    fx.set_agent_env(&[]);
    let row = fx.row("agents:claude_code").await;
    assert_eq!(
        (row.state, row.message.as_deref()),
        (SignInState::SignedOut, Some(GONE))
    );
}

// ------------------------------------------------------ what each turn tells

const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
const ROW: &str = "agents:claude_code";

/// The recorded turns of the tree's fixtures.
const ACCOUNT_ON_HOLD: &str = include_str!("fixtures/claude_stream_account_on_hold.jsonl");
const AUTH_FAILED: &str = include_str!("fixtures/claude_stream_auth_failed.jsonl");
const API_KEY_HELPER: &str = include_str!("fixtures/claude_stream_api_key_helper.jsonl");
const HELLO: &str = include_str!("fixtures/claude_stream_hello.jsonl");
const RATE_LIMITED: &str = include_str!("fixtures/claude_stream_rate_limited.jsonl");

/// The events a recorded stream parses to.
fn events_of(raw: &str) -> Vec<HarnessEvent> {
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .flat_map(|line| {
            parse_events(line).unwrap_or_else(|e| panic!("{line} does not parse: {e}"))
        })
        .collect()
}

/// A real agent service over the fixture's store and program service, with
/// the sign-in service as its environment source, running the scripted
/// `turns` one after the other on one agent.
struct Turns {
    agents: AgentService,
    agent: Agent,
}

impl Fx {
    async fn turns(&self, turns: Vec<Vec<HarnessEvent>>) -> Result<Turns, String> {
        self.turns_with(FakeHarness::scripted(turns)).await
    }

    async fn turns_with(&self, fake: FakeHarness) -> Result<Turns, String> {
        let paths = Paths {
            home: self.home.clone(),
        };
        paths.ensure_dirs().map_err(|e| e.to_string())?;
        let (store, bus, tasks) = (self.store.clone(), self.bus.clone(), TaskScope::new());
        let source: Arc<dyn AgentEnvSource> = Arc::new(self.svc.clone());
        let agents = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus,
            deltas: DeltaHub::new(),
            harness: Arc::new(fake),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks,
            repo_coord: RepoCoordinator::new(store, paths),
            limits: None,
            programs: Some(self.programs.clone()),
            agent_env: Some(source),
        });
        let dir = self.dir.path().join("repo");
        common::init_repo(&dir);
        let repo = agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .map_err(|e| e.to_string())?;
        let agent = agents
            .create_agent(repo.id)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Turns { agents, agent })
    }
}

impl Turns {
    /// Sends a message and waits until the turn ended and the agent is
    /// released; the message's refusal, if any.
    async fn turn(&self) -> Result<(), ServiceError> {
        self.agents.send_message(self.agent.id, "go".into()).await?;
        self.wait_idle(self.agent.id).await;
        Ok(())
    }

    async fn wait_idle(&self, id: AgentId) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while self.agents.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|e| panic!("the turn ends within 60 s: {e}"));
    }

    /// A turn that must be accepted.
    async fn ran(&self) {
        must(self.turn().await, "the message is accepted");
    }
}

impl Fx {
    fn hold(&self) -> Option<smithagents_server::program_hold::HoldRecord> {
        self.programs.hold_record(CLAUDE)
    }

    async fn last_turn(&self) -> Option<TurnFound> {
        let row = self.row(ROW).await;
        row.agents
            .and_then(|agents| agents.last_turn)
            .map(|t| t.found)
    }
}

#[tokio::test]
async fn a_refusal_sets_the_more_specific_reason_last() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let turns = vec![events_of(ACCOUNT_ON_HOLD), events_of(AUTH_FAILED)];
    let run = must(fx.turns(turns).await, "the agent service");
    run.ran().await;
    // E1's `record_run` made it `refused`; then the service made it the more
    // specific reason, its own, remembering where it came from.
    let held = must(fx.hold().ok_or("no hold"), "the hold");
    assert_eq!(held.reason, HoldReason::AccountOnHold);
    assert!(held.owned());
    assert!(
        held.under
            .as_deref()
            .is_some_and(|under| under.starts_with("turn:")),
        "{held:?}"
    );
    // The next message is refused with the sentence of that reason.
    let sentence = hold_sentence(CLAUDE, HoldReason::AccountOnHold, true);
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => assert_eq!(said, sentence),
        other => panic!("the next message was not refused as held: {other:?}"),
    }
    let agent = must(
        Fx::open_agent(&fx.store, AgentProgram::ClaudeCode).await,
        "an open agent",
    );
    let (status, code, message) = fx.message_answer(agent).await;
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (409, "program_held", sentence.as_str())
    );
}

#[tokio::test]
async fn a_turns_plain_refusal_never_replaces_other_sign_in_or_gone() {
    let machine = digest(SignInChoice::Machine, &[]);
    for reason in [HoldReason::OtherSignIn, HoldReason::Gone] {
        let fx = must(Fx::start(Opts::default()).await, "the fixture");
        // A turn that began before the hold stood ends refused under the
        // same assignment.
        let fake = FakeHarness::scripted(vec![events_of(AUTH_FAILED)])
            .with_delay(Duration::from_millis(400));
        let run = must(fx.turns_with(fake).await, "the agent service");
        must(
            run.agents.send_message(run.agent.id, "go".into()).await,
            "the message is accepted",
        );
        must(
            fx.programs
                .set_hold(
                    CLAUDE,
                    reason,
                    None,
                    Some(under(HoldOrigin::Turn, &machine)),
                )
                .await,
            "the hold",
        );
        run.wait_idle(run.agent.id).await;
        assert_eq!(fx.held_as(), Some((reason, true)), "{reason:?}");
        // Try again never lifts either.
        must(fx.programs.try_again(CLAUDE).await, "try again");
        assert_eq!(fx.held_as(), Some((reason, true)), "{reason:?}");
    }
}

#[tokio::test]
async fn a_second_refused_turn_does_not_downgrade_the_more_specific_reason_in_either_order() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    // Two turns of two agents run together, so both began before any hold
    // stood: one reads an account on hold, the other a plain refusal, and
    // whichever ends last, the hold is the more specific reason.
    let fake = FakeHarness::scripted(vec![events_of(ACCOUNT_ON_HOLD), events_of(AUTH_FAILED)])
        .with_delay(Duration::from_millis(400));
    let run = must(fx.turns_with(fake).await, "the agent service");
    let second = must(
        run.agents.create_agent(run.agent.repo_id).await,
        "a second agent",
    );
    for id in [run.agent.id, second.id] {
        must(
            run.agents.send_message(id, "go".into()).await,
            "the message is accepted",
        );
    }
    for id in [run.agent.id, second.id] {
        run.wait_idle(id).await;
    }
    let held = must(fx.hold().ok_or("no hold"), "the hold");
    assert_eq!(held.reason, HoldReason::AccountOnHold, "{held:?}");
    assert!(held.owned());
}

#[tokio::test]
async fn the_recorded_stream_makes_the_row_signed_in_and_a_stream_without_its_source_does_not() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    assert_eq!(fx.last_turn().await, None, "no turn has ended");
    let run = must(fx.turns(vec![events_of(HELLO)]).await, "the agent service");
    run.ran().await;
    let row = fx.row(ROW).await;
    let last = must(
        row.agents
            .as_ref()
            .and_then(|agents| agents.last_turn.clone())
            .ok_or("no last_turn"),
        "the last turn",
    );
    assert_eq!(last.found, TurnFound::Assigned);
    assert_eq!(row.state, SignInState::SignedIn);
    assert_eq!(row.checked_at, Some(last.at), "the turn's end");
    assert!(fx.hold().is_none());

    // The same stream with its `apiKeySource` line removed says nothing of
    // the sign-in: the row's state stays what it was.
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let without = HELLO.replacen("\"apiKeySource\":\"none\",", "", 1);
    assert_ne!(without, HELLO, "the fixture names its source");
    let run = must(
        fx.turns(vec![events_of(&without)]).await,
        "the agent service",
    );
    let before = fx.row(ROW).await;
    run.ran().await;
    let after = fx.row(ROW).await;
    assert_eq!(fx.last_turn().await, Some(TurnFound::Nothing));
    assert_eq!(
        (after.state, after.checked_at),
        (before.state, before.checked_at)
    );

    // A turn that hit the plan's limit is E1's to hold, and says nothing of
    // the sign-in.
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let run = must(
        fx.turns(vec![events_of(RATE_LIMITED)]).await,
        "the agent service",
    );
    run.ran().await;
    assert_eq!(fx.last_turn().await, Some(TurnFound::Nothing));
    let held = must(fx.hold().ok_or("no hold"), "E1's hold");
    assert_eq!((held.reason, held.owned()), (HoldReason::Limit, false));
}

#[tokio::test]
async fn a_key_source_that_is_not_the_assigned_one_holds_as_other_sign_in_under_either_choice() {
    let other = "The agents' last turn used an API key from apiKeyHelper, not the sign-in assigned to them.";
    let own = Opts {
        own_folder: true,
        ..Opts::default()
    };
    let secrets = Opts {
        secrets_choice: true,
        ..Opts::default()
    };
    for (opts, what) in [(secrets, "secrets"), (own, "own_folder")] {
        let fx = must(Fx::start(opts).await, "the fixture");
        if what == "secrets" {
            fx.set_agent_env(&[("CLAUDE_CODE_OAUTH_TOKEN", "tok-5ecret")]);
        }
        let run = must(
            fx.turns(vec![events_of(API_KEY_HELPER)]).await,
            "the agent service",
        );
        run.ran().await;
        let held = must(fx.hold().ok_or("no hold"), what);
        assert_eq!(
            (held.reason, held.owned()),
            (HoldReason::OtherSignIn, true),
            "{what}"
        );
        let row = fx.row(ROW).await;
        assert_eq!(row.state, SignInState::OtherSignIn, "{what}");
        assert_eq!(row.message.as_deref(), Some(other), "{what}");
        assert_eq!(fx.last_turn().await, Some(TurnFound::Other), "{what}");
    }
}

#[tokio::test]
async fn with_the_switch_off_an_other_key_under_an_own_folder_holds_nothing() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            options: SignInOptions {
                hold_on_other_key_under_own_folder: false,
                ..SignInOptions::default()
            },
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let before = fx.row(ROW).await;
    let run = must(
        fx.turns(vec![events_of(API_KEY_HELPER)]).await,
        "the agent service",
    );
    run.ran().await;
    assert_eq!(fx.last_turn().await, Some(TurnFound::Other));
    assert!(fx.hold().is_none(), "{:?}", fx.hold());
    assert_eq!(fx.row(ROW).await.state, before.state);
}

#[tokio::test]
async fn a_failed_turn_of_a_stream_with_a_status_key_changes_nothing_and_says_so() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let failed = vec![
        HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
        HarnessEvent::TurnCompleted {
            session_id: "s".into(),
            is_error: true,
            result_text: None,
        },
    ];
    let run = must(fx.turns(vec![failed]).await, "the agent service");
    let before = fx.row(ROW).await;
    run.ran().await;
    assert_eq!(fx.last_turn().await, Some(TurnFound::NotSignIn));
    let after = fx.row(ROW).await;
    assert_eq!(
        (after.state, after.message, after.checked_at),
        (before.state, before.message, before.checked_at)
    );
    assert!(fx.hold().is_none());
}

#[tokio::test]
async fn a_turn_of_an_unassigned_machine_that_the_program_refuses_holds_through_e1_and_this_plan_agrees(
) {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let run = must(
        fx.turns(vec![events_of(AUTH_FAILED)]).await,
        "the agent service",
    );
    run.ran().await;
    let held = must(fx.hold().ok_or("no hold"), "the hold");
    assert_eq!((held.reason, held.owned()), (HoldReason::Refused, true));
    assert_eq!(held.until, None);
    let row = fx.row(ROW).await;
    assert_eq!(row.state, SignInState::Refused);
    assert_eq!(fx.last_turn().await, Some(TurnFound::Refused));
}

#[tokio::test]
async fn a_turn_is_followed_by_a_sign_ins_updated_that_says_what_it_found() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    // The service's loop runs, as the daemon's does, and its start's check
    // of the agents row has ended: the events below are the turn's.
    let handle = fx.svc.start(&fx.bus);
    fx.until_row(ROW, "the start's check ended", |row| {
        !row.checking && row.checked_at.is_some()
    })
    .await;
    let subscription = must(fx.bus.subscribe(None), "a subscription");
    let mut live = subscription.live;
    let run = must(fx.turns(vec![events_of(HELLO)]).await, "the agent service");
    run.ran().await;
    // What always holds: a `sign_ins_updated` follows the turn (bounded
    // wait). Whether one comes before the release is not an invariant: the
    // turn's own earlier events wake the loop.
    loop {
        let heard = tokio::time::timeout(Duration::from_secs(10), live.recv()).await;
        let kind = must(must(heard, "a sign_ins_updated came"), "the bus").kind;
        if matches!(kind, EventKind::SignInsUpdated {}) {
            break;
        }
    }
    fx.until_row(ROW, "the row says what the turn found", |row| {
        row.agents
            .as_ref()
            .and_then(|agents| agents.last_turn.as_ref())
            .is_some_and(|turn| turn.found == TurnFound::Assigned)
    })
    .await;
    handle.shutdown().await;
}

#[tokio::test]
async fn a_hold_the_store_cannot_keep_still_lets_the_turn_end_release_and_persist() {
    let fx = must(
        Fx::start(Opts {
            holds: Holds::Broken,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let run = must(
        fx.turns(vec![events_of(ACCOUNT_ON_HOLD)]).await,
        "the agent service",
    );
    run.ran().await;
    assert!(!run.agents.turn_in_flight(run.agent.id), "released");
    let kept = must(fx.store.get_agent(run.agent.id).await, "the agent");
    let kept = must(kept.ok_or("no agent"), "the agent");
    assert_eq!(kept.state, AgentState::Dead, "the end was persisted");
    // The hold stands in memory (E1's own, which this plan could not make
    // more specific) and nothing of the failure reached the log but words.
    let held = must(fx.hold().ok_or("no hold"), "the hold in memory");
    assert!(
        matches!(held.reason, HoldReason::Refused | HoldReason::AccountOnHold),
        "{held:?}"
    );
}

// ------------------------------------------- what a check holds and what lifts it

const SIGNED_OUT_ANSWER: &str = r#"{"loggedIn":false}"#;
const SIGNED_IN_ANSWER: &str = r#"{"authMethod":"claude.ai"}"#;
const OTHER_ANSWER: &str = r#"{"authMethod":"api_key_helper"}"#;
const TOKEN_ANSWER: &str = r#"{"authMethod":"oauth_token"}"#;
const TOKEN_NAME: &str = "CLAUDE_CODE_OAUTH_TOKEN";

impl Fx {
    /// What the stand-in's `claude auth status` answers from now on.
    fn stand_in_says(&self, answer: &str) {
        must(
            fs::write(self.records.join("status.json"), answer),
            "the stand-in's answer",
        );
    }

    /// A sign-in service over this fixture's parts and `programs`: the
    /// daemon started again (nothing but the stores is remembered).
    fn again_over(&self, programs: &ProgramService) -> SignInService {
        let sources = DaemonSources::new(
            self.store.clone(),
            self.secrets.clone(),
            self.manager.clone(),
            programs.clone(),
            self.home.clone(),
        );
        SignInService::new(Arc::new(sources), &self.bus, CancellationToken::new())
    }

    async fn check_claude(&self) {
        must(self.svc.check_now(Some(ROW)).await, "the check");
    }

    /// Claude Code's hold as (reason, set by the sign-in service).
    fn held_as(&self) -> Option<(HoldReason, bool)> {
        self.hold().map(|hold| (hold.reason, hold.owned()))
    }

    /// The program service again, over the store the holds are kept in.
    async fn programs_again(&self) -> ProgramService {
        must(
            Fx::programs(&self.manager, &self.store, self.dir.path(), Holds::Kept).await,
            "the program service again",
        )
    }

    /// Rewrites the settings row to the machine's own sign-in for every
    /// program: what a person's choice leaves, before a daemon starts again.
    async fn choose_the_machine(&self) {
        let record = must(
            serde_json::to_value(SignInsRecord::default()),
            "the default record",
        );
        must(
            self.store.set_setting("sign_ins", &record).await,
            "the record is stored",
        );
    }
}

/// The row of Claude Code of `svc` once a check of it has ended.
async fn checked_row(svc: &SignInService) -> SignIn {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let overview = svc.overview().await;
        let row = overview.sign_ins.into_iter().find(|row| row.id == ROW);
        let row = row.unwrap_or_else(|| panic!("no row {ROW}"));
        if !row.checking && row.checked_at.is_some() {
            return row;
        }
        assert!(Instant::now() < deadline, "the check never ended: {row:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits, at most 10 s for each event, until a `sign_ins_updated` has come.
/// (The fixture's program service is not started, so it has no bus and says
/// nothing of `programs_updated`: that event is its own, pinned by
/// `program_holds.rs`.)
async fn a_sign_ins_updated_came(
    live: &mut tokio::sync::broadcast::Receiver<smithagents_core::event::Event>,
) {
    loop {
        let heard = tokio::time::timeout(Duration::from_secs(10), live.recv()).await;
        let kind = must(must(heard, "an event came"), "the bus").kind;
        if matches!(kind, EventKind::SignInsUpdated {}) {
            return;
        }
    }
}

#[tokio::test]
async fn an_unrequested_check_never_lifts_a_turns_refusal_or_e1s_own_but_a_persons_check_does() {
    let machine = digest(SignInChoice::Machine, &[]);
    // A turn's refusal, then E1's own (no `under`), each met by the start's
    // check (a check nobody asked for) of a daemon started again. The
    // interval check is the same one by `hold_rules`' table and the unit
    // tests of the service: an interval is five minutes at the least.
    for remembered in [Some(under(HoldOrigin::Turn, &machine)), None] {
        let fx = must(Fx::start(Opts::default()).await, "the fixture");
        must(
            fx.programs
                .set_hold(CLAUDE, HoldReason::Refused, None, remembered)
                .await,
            "the refusal",
        );
        let svc = fx.again_over(&fx.programs);
        let handle = svc.start(&fx.bus);
        let row = checked_row(&svc).await;
        assert_eq!(fx.held_as().map(|held| held.0), Some(HoldReason::Refused));
        assert_eq!(row.state, SignInState::Refused, "the row is the worse");
        handle.shutdown().await;

        // A person's check lifts it, and the overview says so.
        let subscription = must(fx.bus.subscribe(None), "a subscription");
        let mut live = subscription.live;
        let app = must(fx.router(), "the router");
        let body = json!({"id": ROW});
        let (status, _) = call(&app, Method::POST, "/v1/sign-ins/check", body).await;
        assert_eq!(status, 202);
        fx.until("the person's check lifted it", |fx| fx.hold().is_none())
            .await;
        a_sign_ins_updated_came(&mut live).await;
        assert_eq!(fx.row(ROW).await.state, SignInState::SignedIn);
    }
    // A refusal that remembers another assignment is an assignment that
    // changed: the start's check lifts it.
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let another = under(HoldOrigin::Turn, &"ab".repeat(32));
    must(
        fx.programs
            .set_hold(CLAUDE, HoldReason::Refused, None, Some(another))
            .await,
        "the refusal",
    );
    let handle = fx.again_over(&fx.programs).start(&fx.bus);
    fx.until("the start's check lifted it", |fx| fx.hold().is_none())
        .await;
    handle.shutdown().await;
}

#[tokio::test]
async fn a_signed_out_own_folder_holds_and_the_login_lifts_it() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let own = fx.home.join("claude-config");
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    fx.check_claude().await;
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    let remembered = fx.hold().and_then(|hold| hold.under).unwrap_or_default();
    assert!(remembered.starts_with("check:"), "{remembered}");
    assert_eq!(fx.row(ROW).await.state, SignInState::SignedOut);
    // Try again never lifts it.
    must(fx.programs.try_again(CLAUDE).await, "try again");
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    // The login, read in the daemon's own folder, lifts it at a person's check.
    fx.stand_in_says(&status_in(&own));
    fx.check_claude().await;
    assert_eq!(fx.held_as(), None);
    assert_eq!(fx.row(ROW).await.state, SignInState::SignedIn);
    // A hold a check made is also lifted by any check, the start's too,
    // when the answer names no folder.
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    fx.check_claude().await;
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    fx.stand_in_says(SIGNED_IN_ANSWER);
    let handle = fx.again_over(&fx.programs).start(&fx.bus);
    fx.until("the start's check lifted it", |fx| fx.hold().is_none())
        .await;
    handle.shutdown().await;
}

#[tokio::test]
async fn a_signed_out_unassigned_machine_holds_nothing_and_a_check_hold_ends_with_the_assignment() {
    // Nothing assigned: the row reads signed out and no hold is set.
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    fx.check_claude().await;
    assert_eq!(fx.row(ROW).await.state, SignInState::SignedOut);
    assert_eq!(fx.held_as(), None);

    // Assigned `secrets` with a token: signed out holds.
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            holds: Holds::Kept,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    fx.set_agent_env(&[(TOKEN_NAME, "tok-5ecret")]);
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    fx.check_claude().await;
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    // The record is rewritten to the machine, the token removed, and the
    // daemon started again, the stand-in still signed out.
    fx.set_agent_env(&[]);
    fx.choose_the_machine().await;
    let programs = fx.programs_again().await;
    assert!(programs.hold_record(CLAUDE).is_some(), "the hold was kept");
    let svc = fx.again_over(&programs);
    // No start is let through before the start's check lifts the hold.
    let agent = must(
        Fx::open_agent(&fx.store, AgentProgram::ClaudeCode).await,
        "an open agent",
    );
    let (status, code, _) = fx.message_answer_over(agent, &programs, &svc).await;
    assert_eq!((status, code.as_str()), (409, "program_held"));
    let handle = svc.start(&fx.bus);
    let deadline = Instant::now() + Duration::from_secs(30);
    while programs.hold_record(CLAUDE).is_some() {
        assert!(
            Instant::now() < deadline,
            "the start's check never lifted it"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(checked_row(&svc).await.state, SignInState::SignedOut);
    assert!(
        programs.hold_record(CLAUDE).is_none(),
        "nothing is set again"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn other_sign_in_from_a_check_holds_and_lifts_when_the_expected_method_returns() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    fx.stand_in_says(OTHER_ANSWER);
    fx.check_claude().await;
    assert_eq!(fx.held_as(), Some((HoldReason::OtherSignIn, true)));
    assert_eq!(fx.row(ROW).await.state, SignInState::OtherSignIn);
    fx.stand_in_says(SIGNED_IN_ANSWER);
    fx.check_claude().await;
    assert_eq!(fx.held_as(), None);
    assert_eq!(fx.row(ROW).await.state, SignInState::SignedIn);
}

#[tokio::test]
async fn the_hold_survives_a_restart_and_the_start_check_does_not_lift_a_turns_refusal() {
    let machine = digest(SignInChoice::Machine, &[]);
    for remembered in [Some(under(HoldOrigin::Turn, &machine)), None] {
        let fx = must(
            Fx::start(Opts {
                holds: Holds::Kept,
                ..Opts::default()
            })
            .await,
            "the fixture",
        );
        must(
            fx.programs
                .set_hold(CLAUDE, HoldReason::Refused, None, remembered)
                .await,
            "the refusal",
        );
        let programs = fx.programs_again().await;
        let kept = programs.hold_record(CLAUDE);
        assert_eq!(
            kept.as_ref().map(|hold| hold.reason),
            Some(HoldReason::Refused)
        );
        let svc = fx.again_over(&programs);
        let handle = svc.start(&fx.bus);
        let row = checked_row(&svc).await;
        assert_eq!(programs.hold_record(CLAUDE), kept, "the hold is as it was");
        assert_eq!(row.state, SignInState::Refused);
        handle.shutdown().await;
    }
}

#[tokio::test]
async fn a_gone_assignment_is_set_at_the_start_and_lifted_when_a_pointer_returns_or_the_machine_is_chosen_even_on_a_signed_out_machine(
) {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            codex_agent: true,
            codex_secrets: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let codex = || {
        fx.programs
            .hold_record(AgentProgram::Codex)
            .map(|h| h.reason)
    };
    let gone = Some(HoldReason::Gone);
    // The start's check of Claude Code sets it; Codex is never checked, and
    // gets it when Secrets are heard from.
    let handle = fx.svc.start(&fx.bus);
    fx.until("the start's check held Claude Code", |fx| {
        fx.held_as() == Some((HoldReason::Gone, true))
    })
    .await;
    assert!(
        fx.auth_log().is_empty(),
        "no `claude` ran for a gone sign-in"
    );
    assert_eq!(codex(), None, "nothing has looked at Codex yet");
    fx.bus.publish(EventKind::SecretsUpdated {});
    fx.until("Secrets were heard", |_| codex() == gone).await;

    // The pointers come back: both holds are lifted, Codex's without a check.
    fx.set_agent_env(&[(TOKEN_NAME, "tok-5ecret"), ("OPENAI_API_KEY", "key-5ecret")]);
    fx.bus.publish(EventKind::SecretsUpdated {});
    fx.until("both were lifted", |fx| {
        fx.held_as().is_none() && codex().is_none()
    })
    .await;

    // They go again, and the machine is chosen on a daemon started again,
    // the stand-in signed out: the holds are lifted and nothing else is set.
    fx.set_agent_env(&[]);
    fx.bus.publish(EventKind::SecretsUpdated {});
    fx.until("both were held again", |fx| {
        fx.held_as() == Some((HoldReason::Gone, true)) && codex() == gone
    })
    .await;
    handle.shutdown().await;
    fx.choose_the_machine().await;
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    let again = fx.again_over(&fx.programs);
    let handle = again.start(&fx.bus);
    fx.until("the start's check lifted Claude Code's", |fx| {
        fx.held_as().is_none()
    })
    .await;
    fx.bus.publish(EventKind::SecretsUpdated {});
    fx.until("Codex's was lifted without a check", |_| codex().is_none())
        .await;
    assert_eq!(checked_row(&again).await.state, SignInState::SignedOut);
    assert_eq!(fx.held_as(), None, "a signed-out machine holds nothing");
    handle.shutdown().await;
}

#[tokio::test]
async fn a_gone_hold_once_lifted_lets_the_next_message_be_sent() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let completed = vec![HarnessEvent::TurnCompleted {
        session_id: "s".into(),
        is_error: false,
        result_text: None,
    }];
    let run = must(fx.turns(vec![completed]).await, "the agent service");
    // The pointer is gone: the message is refused with the gone sentence.
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => assert_eq!(said, GONE),
        other => panic!("the message was not refused as held: {other:?}"),
    }
    assert_eq!(fx.held_as(), Some((HoldReason::Gone, true)));
    // The start's check ends first (the pointer is still gone), then an
    // assignment is made again: Secrets are heard from and the hold is
    // lifted, with no check between. The stand-in answers what a token
    // reads as, so a check that follows finds nothing else.
    fx.stand_in_says(TOKEN_ANSWER);
    let handle = fx.svc.start(&fx.bus);
    checked_row(&fx.svc).await;
    assert_eq!(fx.held_as(), Some((HoldReason::Gone, true)));
    fx.set_agent_env(&[(TOKEN_NAME, "tok-5ecret")]);
    fx.bus.publish(EventKind::SecretsUpdated {});
    fx.until("the hold was lifted", |fx| fx.held_as().is_none())
        .await;
    // A check of the assignment finds it signed in and holds nothing.
    fx.check_claude().await;
    assert_eq!(fx.held_as(), None);
    // The next message is sent: the turn runs and nothing refuses it.
    run.ran().await;
    assert_eq!(fx.held_as(), None);
    handle.shutdown().await;
}

/// What the route lends the service: the agent service's quiet window. It
/// answers as the route's adapter does (`api/sign_ins.rs`): a store that
/// cannot be read is `Unreadable`, anything else is a turn or a start in
/// flight.
struct Lent(AgentService);

struct Window(smithagents_server::service::QuietProgram);

impl QuietAgents for Window {
    fn agents(&self) -> &[AgentId] {
        self.0.agents()
    }
}

#[async_trait::async_trait]
impl AgentSessions for Lent {
    async fn quiet(&self, program: AgentProgram) -> Result<Box<dyn QuietAgents>, AgentsBusy> {
        match self.0.quiet_program(program).await {
            Ok(window) => Ok(Box::new(Window(window))),
            Err(ServiceError::Store(e)) => Err(AgentsBusy::Unreadable(e)),
            Err(_) => Err(AgentsBusy::InFlight),
        }
    }
}

/// A window whose agents cannot be read.
struct Unreadable;

#[async_trait::async_trait]
impl AgentSessions for Unreadable {
    async fn quiet(&self, _program: AgentProgram) -> Result<Box<dyn QuietAgents>, AgentsBusy> {
        Err(AgentsBusy::Unreadable(
            smithagents_server::store::StoreError::Conflict("made-up failure".into()),
        ))
    }
}

#[tokio::test]
async fn an_assignment_made_while_the_program_is_held_gone_lifts_the_hold_and_the_next_message_is_sent(
) {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let completed = vec![HarnessEvent::TurnCompleted {
        session_id: "s".into(),
        is_error: false,
        result_text: None,
    }];
    let run = must(fx.turns(vec![completed]).await, "the agent service");
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => assert_eq!(said, GONE),
        other => panic!("the message was not refused as held: {other:?}"),
    }
    assert_eq!(fx.held_as(), Some((HoldReason::Gone, true)));
    fx.stand_in_says(SIGNED_IN_ANSWER);

    // The person chooses the machine's own sign-in. The record is kept, the
    // gone rule reads the new choice, and the person's check that follows
    // reads `signed_in`, which lifts the hold.
    let request = SignInAgentsRequest {
        choice: SignInChoice::Machine,
        label: None,
        assigned_on: None,
    };
    must(
        fx.svc
            .assign(CLAUDE, &request, &Lent(run.agents.clone()))
            .await,
        "the assignment",
    );
    fx.until("the hold was lifted", |fx| fx.held_as().is_none())
        .await;
    let row = checked_row(&fx.svc).await;
    assert_eq!(row.state, SignInState::SignedIn);
    assert_eq!(
        row.agents.map(|agents| agents.choice),
        Some(SignInChoice::Machine)
    );
    // The next message is sent: the turn runs and nothing refuses it.
    run.ran().await;
    assert_eq!(fx.held_as(), None);
}

/// A fixture held `gone` (the choice `secrets`, its pointer removed), with
/// the agent service and the message that was refused for it.
async fn held_gone() -> (Fx, Turns) {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let run = must(fx.turns(vec![]).await, "the agent service");
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => assert_eq!(said, GONE),
        other => panic!("the message was not refused as held: {other:?}"),
    }
    assert_eq!(fx.held_as(), Some((HoldReason::Gone, true)));
    (fx, run)
}

#[tokio::test]
async fn a_gone_assignment_changed_to_an_own_folder_waits_for_the_check_that_reads_it() {
    let (fx, run) = held_gone().await;
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    must(
        fx.svc
            .assign(
                CLAUDE,
                &assigning(SignInChoice::OwnFolder),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    // Nothing lifted `gone` before a reading: the queue is not woken to
    // start under a folder with no login.
    assert!(fx.held_as().is_some(), "gone waits for the check");
    fx.until("the check held it signed out", |fx| {
        fx.held_as() == Some((HoldReason::SignedOut, true))
    })
    .await;
    // No message starts a turn: it is refused.
    match run.turn().await {
        Err(ServiceError::ProgramHeld(_)) => {}
        other => panic!("a start ran under an empty folder: {other:?}"),
    }
}

#[tokio::test]
async fn another_programs_assignment_leaves_a_waiting_gone_alone() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            codex_agent: true,
            hold: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let run = must(fx.turns(vec![]).await, "the agent service");
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => assert_eq!(said, GONE),
        other => panic!("the message was not refused as held: {other:?}"),
    }
    assert_eq!(fx.held_as(), Some((HoldReason::Gone, true)));
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    must(
        fx.svc
            .assign(
                CLAUDE,
                &assigning(SignInChoice::OwnFolder),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    // The person's check has begun and waits on the hold file.
    fx.until("the check began", |fx| fx.auth_log().len() == 1)
        .await;
    must(
        fx.svc
            .assign(
                AgentProgram::Codex,
                &assigning(SignInChoice::OwnFolder),
                &Lent(run.agents.clone()),
            )
            .await,
        "the other program's assignment",
    );
    assert!(
        fx.held_as().is_some(),
        "gone waits for its own program's check"
    );
    must(fs::remove_file(fx.hold_file()), "releasing the check");
    fx.until("the check held it signed out", |fx| {
        fx.held_as() == Some((HoldReason::SignedOut, true))
    })
    .await;
}

#[tokio::test]
async fn a_gone_assignment_changed_to_the_machines_lifts_at_once() {
    let (fx, run) = held_gone().await;
    fx.stand_in_says(SIGNED_OUT_ANSWER);
    must(
        fx.svc
            .assign(
                CLAUDE,
                &assigning(SignInChoice::Machine),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    // An unassigned row holds nothing: lifted before any check, and a
    // signed-out machine sets none after it.
    assert_eq!(fx.held_as(), None);
    fx.until("the check ended", |_| !fx.auth_log().is_empty())
        .await;
    assert_eq!(fx.held_as(), None);
}

#[tokio::test]
async fn a_gone_assignment_is_lifted_by_a_check_that_cannot_tell() {
    // Claude Code's check fails to tell (an answer that is not one): the
    // person's check reads `unknown`, which lifts `gone`.
    let (fx, run) = held_gone().await;
    fx.stand_in_says("not an answer");
    must(
        fx.svc
            .assign(
                CLAUDE,
                &assigning(SignInChoice::OwnFolder),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    assert!(fx.held_as().is_some(), "gone waits for the check");
    fx.until("the check that could not tell lifted it", |fx| {
        fx.held_as().is_none()
    })
    .await;
    assert!(!fx.auth_log().is_empty(), "the check ran");
}

#[tokio::test]
async fn a_persons_check_that_cannot_tell_after_a_changed_assignment_lifts_a_turns_other_sign_in() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let run = must(
        fx.turns(vec![events_of(API_KEY_HELPER)]).await,
        "the agent service",
    );
    run.ran().await;
    assert_eq!(fx.held_as(), Some((HoldReason::OtherSignIn, true)));
    // Claude Code's check cannot tell.
    fx.stand_in_says("not an answer");

    // The same assignment first: a person's check that cannot tell keeps
    // the hold. The check joins the flight, whose run reconciles before it
    // ends, so nothing is waited for.
    let before = fx.auth_runs("auth status --json");
    must(
        fx.svc.check_now(Some("agents:claude_code")).await,
        "the check",
    );
    assert_eq!(fx.held_as(), Some((HoldReason::OtherSignIn, true)));
    assert_eq!(fx.auth_runs("auth status --json"), before + 1);

    // The assignment changes (own folder to Secrets) and its person's
    // check reads unknown: the hold, which spoke of the old assignment,
    // ends.
    fx.set_agent_env(&[("CLAUDE_CODE_OAUTH_TOKEN", "tok-5ecret")]);
    must(
        fx.svc
            .assign(
                CLAUDE,
                &assigning(SignInChoice::Secrets),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    fx.until("the check that could not tell lifted it", |fx| {
        fx.held_as().is_none()
    })
    .await;
    assert!(
        fx.auth_log()
            .iter()
            .all(|line| line == "auth status --json"),
        "{:?}",
        fx.auth_log()
    );
}

#[tokio::test]
async fn a_persons_check_begun_under_the_old_assignment_does_not_end_other_sign_in() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            hold: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let fake = FakeHarness::scripted(vec![]);
    let run = must(fx.turns_with(fake.clone()).await, "the agent service");
    // A turn held the program as `other_sign_in` under the own folder.
    must(
        fx.programs
            .set_hold(
                CLAUDE,
                HoldReason::OtherSignIn,
                None,
                Some(under(
                    HoldOrigin::Turn,
                    &digest(SignInChoice::OwnFolder, &[]),
                )),
            )
            .await,
        "the hold",
    );
    // Claude Code's check cannot tell.
    fx.stand_in_says("not an answer");
    // A person's check begins under the own folder and waits on the hold file.
    must(fx.svc.request_check(Some(ROW)).await, "the check");
    fx.until("the person's check began", |fx| {
        fx.auth_runs("auth status --json") == 1
    })
    .await;
    // The assignment changes while it runs. (If the machine stalls past the
    // check's time limit before the assignment is saved, this test cannot
    // see the bug; the unit test in `sign_ins/mod.rs` pins both halves.)
    fx.set_agent_env(&[("CLAUDE_CODE_OAUTH_TOKEN", "tok-5ecret")]);
    must(
        fx.svc
            .assign(
                CLAUDE,
                &assigning(SignInChoice::Secrets),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    assert_eq!(fx.held_as(), Some((HoldReason::OtherSignIn, true)));
    // The check that follows is held too, on a file of its own (the second
    // run of `claude auth`), so the old check's end can be told apart from
    // the end of the one that decides.
    must(
        fs::write(fx.records.join("hold.2"), ""),
        "the follow-up check is held",
    );
    // The old check ends: it read the old assignment, so it keeps the hold.
    must(fs::remove_file(fx.hold_file()), "the hold is let go");
    fx.until("the follow-up check began", |fx| {
        fx.auth_runs("auth status --json") >= 2
    })
    .await;
    // The follow-up is held, so only the old check has ended, and the hold,
    // which spoke of the old assignment, stands: no start is let through.
    assert_eq!(fx.auth_runs("auth status --json"), 2, "{:?}", fx.auth_log());
    assert_eq!(
        fx.held_as(),
        Some((HoldReason::OtherSignIn, true)),
        "the old check lifted the hold"
    );
    match run.turn().await {
        Err(ServiceError::ProgramHeld(_)) => {}
        other => panic!("a start was let through while the hold stood: {other:?}"),
    }
    assert!(fake.requests().is_empty(), "no turn ran under the hold");
    // The follow-up, begun under the new assignment, ends: it lifts the hold.
    must(
        fs::remove_file(fx.records.join("hold.2")),
        "the follow-up is let go",
    );
    fx.until("the hold ended", |fx| fx.held_as().is_none())
        .await;
    assert!(
        fake.requests().is_empty(),
        "a turn ran before anyone asked for one"
    );
}

#[tokio::test]
async fn a_gone_codex_has_no_check_and_the_assignment_reconciles_it_at_once() {
    let fx = must(
        Fx::start(Opts {
            codex_agent: true,
            codex_secrets: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let codex = || {
        fx.programs
            .hold_record(AgentProgram::Codex)
            .map(|h| h.reason)
    };
    let handle = fx.svc.start(&fx.bus);
    fx.bus.publish(EventKind::SecretsUpdated {});
    fx.until("Codex is held gone", |_| codex() == Some(HoldReason::Gone))
        .await;
    let run = must(fx.turns(vec![]).await, "the agent service");
    must(
        fx.svc
            .assign(
                AgentProgram::Codex,
                &assigning(SignInChoice::OwnFolder),
                &Lent(run.agents.clone()),
            )
            .await,
        "the assignment",
    );
    // No check of Codex ever reads: the assignment's own reconcile does.
    fx.until("it was lifted", |_| codex().is_none()).await;
    handle.shutdown().await;
}

/// The CLI session an agent keeps, read from the store.
async fn session_of(store: &Store, id: AgentId) -> Option<String> {
    let agent = must(store.get_agent(id).await, "the agent");
    agent
        .unwrap_or_else(|| panic!("no such agent"))
        .harness_session_id
}

/// An assignment to `choice`, with no label and no date.
fn assigning(choice: SignInChoice) -> SignInAgentsRequest {
    SignInAgentsRequest {
        choice,
        label: None,
        assigned_on: None,
    }
}

#[tokio::test]
async fn the_daemons_save_keeps_the_record_and_forgets_the_sessions_together_or_neither() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let run = must(fx.turns(vec![]).await, "the agent service");
    let id = run.agent.id;
    must(fx.store.set_harness_session(id, "s1").await, "a session");
    let to_own = assigning(SignInChoice::OwnFolder);
    let lent = Lent(run.agents.clone());

    // The database turns every update of an agent down: the record is not
    // kept and the session is not forgotten.
    let mut conn = must(
        SqliteConnectOptions::new()
            .filename(fx.home.join("smithagents.db"))
            .connect()
            .await,
        "a connection to the daemon's database",
    );
    must(
        sqlx::query(
            "CREATE TRIGGER refuse_agent_updates BEFORE UPDATE ON agents \
             BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
        )
        .execute(&mut conn)
        .await,
        "the trigger",
    );
    let refused = fx.svc.assign(CLAUDE, &to_own, &lent).await;
    assert!(matches!(refused, Err(SignInError::Save(_))), "{refused:?}");
    assert_eq!(session_of(&fx.store, id).await.as_deref(), Some("s1"));
    // The record is read from the store, never from the service's copy, which
    // is replaced only after a save went through: a save that kept the
    // settings row and then failed on the sessions is caught here.
    let stored = smithagents_server::sign_ins::record::load(&fx.store).await;
    assert_eq!(
        stored.assignment(CLAUDE).choice,
        SignInChoice::Machine,
        "the stored record is as it was"
    );

    // With the trigger gone, the record is kept and the session is forgotten
    // in the same step; the chat stays.
    must(
        sqlx::query("DROP TRIGGER refuse_agent_updates")
            .execute(&mut conn)
            .await,
        "the trigger is dropped",
    );
    must(
        fx.svc.assign(CLAUDE, &to_own, &lent).await,
        "the assignment",
    );
    assert_eq!(session_of(&fx.store, id).await, None);
    let kept = must(fx.row(ROW).await.agents.ok_or("no agents"), "the row");
    assert_eq!(kept.choice, SignInChoice::OwnFolder);
    let stored = smithagents_server::sign_ins::record::load(&fx.store).await;
    assert_eq!(stored.assignment(CLAUDE).choice, SignInChoice::OwnFolder);
}

#[tokio::test]
async fn open_agents_that_cannot_be_read_refuse_the_assignment_and_change_nothing() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let refused = fx
        .svc
        .assign(CLAUDE, &assigning(SignInChoice::OwnFolder), &Unreadable)
        .await;
    assert!(matches!(refused, Err(SignInError::Save(_))), "{refused:?}");
    let row = must(fx.row(ROW).await.agents.ok_or("no agents"), "the row");
    assert_eq!(row.choice, SignInChoice::Machine);
    assert!(
        !fx.home.join("claude-config").exists(),
        "no folder was made for a refusal"
    );
}

// ------------------------------------------------------------- the sign-out

impl Fx {
    /// The count of `auth` runs whose arguments were `args`.
    fn auth_runs(&self, args: &str) -> usize {
        self.auth_log().iter().filter(|line| *line == args).count()
    }

    /// Waits until the check a sign-out began has ended, read from the row:
    /// not checking, and signed out.
    async fn until_signed_out(&self) {
        self.until_row(ROW, "the row reads signed out", |row| {
            !row.checking && row.state == SignInState::SignedOut
        })
        .await;
    }
}

#[tokio::test]
async fn signing_out_an_own_folder_runs_logout_with_that_folder_and_holds_the_program() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let run = must(fx.turns(vec![]).await, "the agent service");
    must(fx.svc.sign_out(CLAUDE).await, "the sign-out");
    fx.until_signed_out().await;

    // One logout, then the check that read the folder signed out.
    let log = fx.auth_log();
    assert_eq!(fx.auth_runs("auth logout"), 1, "{log:?}");
    let tail: Vec<&str> = log.iter().rev().take(2).rev().map(String::as_str).collect();
    assert_eq!(tail, ["auth logout", "auth status --json"]);
    // Every `auth` run had the daemon's own folder, the logout too.
    let own = fx.home.join("claude-config");
    let own = own.to_str().unwrap_or_default().to_owned();
    let folders = fx.auth_folders();
    assert!(folders.len() >= 2, "{folders:?}");
    assert!(folders.iter().all(|folder| *folder == own), "{folders:?}");
    // The program is held, by the assignment's check, and says why.
    let row = fx.row(ROW).await;
    let hold = row.agents.and_then(|agents| agents.hold);
    assert_eq!(
        hold.map(|hold| hold.reason),
        Some(smithagents_core::sign_ins::SignInHoldReason::SignedOut)
    );
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    // The next message is refused as held, with that reason's sentence.
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => {
            assert_eq!(said, hold_sentence(CLAUDE, HoldReason::SignedOut, true));
        }
        other => panic!("the message was not refused as held: {other:?}"),
    }
}

#[tokio::test]
async fn only_an_own_folder_is_signed_out_from_here_and_codex_is_refused_whatever_it_has() {
    for choice in [SignInChoice::Machine, SignInChoice::Secrets] {
        let fx = must(
            Fx::start(Opts {
                secrets_choice: choice == SignInChoice::Secrets,
                ..Opts::default()
            })
            .await,
            "the fixture",
        );
        let refused = fx.svc.sign_out(CLAUDE).await;
        assert!(
            matches!(refused, Err(SignInError::NotOwnFolder)),
            "{choice:?}"
        );
        assert_eq!(
            must(refused.err().ok_or("no error"), "the error").to_string(),
            "Only this daemon's own sign-in folder can be signed out from here."
        );
        assert_eq!(fx.auth_runs("auth logout"), 0, "{choice:?}");
    }
    let fx = must(
        Fx::start(Opts {
            codex_agent: true,
            codex_own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let refused = fx.svc.sign_out(AgentProgram::Codex).await;
    match refused {
        Err(SignInError::ProgramUnavailable(said)) => {
            assert_eq!(said, "This daemon cannot run Codex yet.");
        }
        other => panic!("not refused as unavailable: {other:?}"),
    }
    let codex = fx.row("agents:codex").await;
    assert!(!codex.sign_out.is_some_and(|out| out.by_daemon));
    assert_eq!(fx.auth_runs("auth logout"), 0);
}

#[tokio::test]
async fn a_logout_never_runs_when_the_own_folder_cannot_be_made() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    // A file where the folder belongs: it cannot be made, so nothing runs.
    must(fs::write(fx.home.join("claude-config"), "x"), "the file");
    let refused = fx.svc.sign_out(CLAUDE).await;
    assert!(
        matches!(refused, Err(SignInError::FolderNotMade(_))),
        "{refused:?}"
    );
    assert_eq!(fx.auth_runs("auth logout"), 0, "nothing ran");
    assert!(fx.auth_log().is_empty(), "{:?}", fx.auth_log());
}

#[tokio::test]
async fn a_logout_that_fails_or_hangs_answers_a_fixed_sentence_and_never_what_it_printed() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            logout_exit: Some(3),
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let failed = must(
        fx.svc.sign_out(CLAUDE).await.err().ok_or("no error"),
        "it fails",
    );
    assert!(matches!(
        failed,
        SignInError::CommandFailed {
            status: Some(3),
            ..
        }
    ));
    assert_eq!(
        failed.to_string(),
        "Claude Code could not sign out (exit status 3)."
    );
    // The row is not checked again for a sign-out that did not happen.
    assert_eq!(fx.auth_runs("auth status --json"), 0);

    let slow = must(
        Fx::start(Opts {
            own_folder: true,
            logout_hangs: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let hung = must(
        slow.svc.sign_out(CLAUDE).await.err().ok_or("no error"),
        "it hangs",
    );
    assert!(matches!(hung, SignInError::TimedOut { .. }), "{hung:?}");
    assert_eq!(
        hung.to_string(),
        "Claude Code did not sign out within 10 s."
    );

    // The stand-in prints LEAK-5ecret on both streams: none of it is in an
    // error, its debug text or the log, and the folder's path is not either.
    for (fx, error) in [(&fx, &failed), (&slow, &hung)] {
        let own = fx.home.join("claude-config");
        let shown = format!("{error} {error:?}");
        let log = logs().text();
        for needle in ["LEAK-5ecret", own.to_str().unwrap_or("/")] {
            assert!(!shown.contains(needle), "{needle} is in an error");
            assert!(!log.contains(needle), "{needle} is in the log");
        }
    }
}

#[tokio::test]
async fn a_sign_out_while_a_check_is_held_ends_signed_out_with_the_hold_set_and_two_status_runs() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            hold: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    // A check begun before the logout waits on the stand-in's hold file.
    must(fx.svc.request_check(Some(ROW)).await, "the check");
    fx.until("the held check began", |fx| {
        fx.auth_runs("auth status --json") == 1
    })
    .await;
    // The logout is not held, and answers while that check is.
    must(fx.svc.sign_out(CLAUDE).await, "the sign-out");
    must(fs::remove_file(fx.hold_file()), "the hold is let go");
    fx.until_signed_out().await;
    fx.until("both status runs ended", |fx| {
        fx.auth_runs("auth status --json") == 2
    })
    .await;
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    assert_eq!(fx.auth_runs("auth logout"), 1);
    assert_eq!(
        fx.auth_runs("auth status --json"),
        2,
        "the held check, then the one the asked count ran"
    );
}

#[tokio::test]
async fn the_daemon_never_signs_in_whatever_route_is_driven() {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    let app = must(fx.router(), "the router");
    let plain = |method: Method, path: &str, body: Value| {
        let (app, path) = (app.clone(), path.to_owned());
        async move { call(&app, method, &path, body).await.0 }
    };
    assert_eq!(plain(Method::GET, "/v1/sign-ins", Value::Null).await, 200);
    assert_eq!(
        plain(Method::POST, "/v1/sign-ins/check", json!({})).await,
        202
    );
    fx.until_state(ROW, SignInState::SignedIn).await;
    for choice in ["machine", "secrets", "own_folder"] {
        let body = json!({"choice": choice, "label": null, "assigned_on": null});
        let put = plain(Method::PUT, "/v1/sign-ins/agents/claude_code", body).await;
        assert!(put == 204 || put == 409, "{choice}: {put}");
    }
    let out = plain(
        Method::POST,
        "/v1/sign-ins/agents/claude_code/sign-out",
        json!({}),
    )
    .await;
    assert_eq!(out, 204);
    fx.until_signed_out().await;
    for line in fx.auth_log() {
        assert!(
            matches!(line.as_str(), "auth status --json" | "auth logout"),
            "{line}"
        );
    }
    assert!(
        fx.vault.calls().iter().all(|call| !call.contains("login")),
        "{:?}",
        fx.vault.calls()
    );
    assert!(
        fx.gh_calls()
            .iter()
            .all(|call| !call.contains("auth login")),
        "{:?}",
        fx.gh_calls()
    );
}

#[tokio::test]
async fn a_sign_out_while_a_turn_runs_never_waits_for_it_and_its_refusal_after_does_not_replace_signed_out(
) {
    let fx = must(
        Fx::start(Opts {
            own_folder: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    // A turn that lasts (a pause before each event) and ends refused.
    let slow =
        FakeHarness::scripted(vec![events_of(AUTH_FAILED)]).with_delay(Duration::from_millis(400));
    let run = must(fx.turns_with(slow).await, "the agent service");
    must(
        run.agents.send_message(run.agent.id, "go".into()).await,
        "the message",
    );
    assert!(run.agents.turn_in_flight(run.agent.id));

    // The sign-out answers (never `turn_in_progress`) while the turn runs.
    must(fx.svc.sign_out(CLAUDE).await, "the sign-out");
    fx.until_signed_out().await;
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    assert!(
        run.agents.turn_in_flight(run.agent.id),
        "the turn went on under the sign-out"
    );

    // The turn ends refused: the more specific reason stands.
    run.wait_idle(run.agent.id).await;
    assert_eq!(fx.held_as(), Some((HoldReason::SignedOut, true)));
    let row = fx.row(ROW).await;
    assert_eq!(
        row.agents
            .and_then(|agents| agents.hold)
            .map(|hold| hold.reason),
        Some(smithagents_core::sign_ins::SignInHoldReason::SignedOut)
    );
    assert_eq!(row.state, SignInState::SignedOut);
}

// ------------------------------------------- the proofs of the assignment

#[tokio::test]
async fn a_turn_refused_while_the_choice_is_secrets_with_no_variable_never_runs() {
    // The token flow is half done: the choice is `secrets` and no variable
    // is in `[agent_env]` yet.
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    // Through the route: 409 `program_held` with the gone sentence.
    let agent = must(
        Fx::open_agent(&fx.store, AgentProgram::ClaudeCode).await,
        "an open agent",
    );
    let (status, code, message) = fx.message_answer(agent).await;
    assert_eq!(
        (status, code.as_str(), message.as_str()),
        (409, "program_held", GONE)
    );
    // Through the agent service, over a harness that records each run: it
    // was never asked to run (the harness's requests), and no check ran (the
    // `claude auth` log).
    let fake = FakeHarness::scripted(vec![]);
    let run = must(fx.turns_with(fake.clone()).await, "the agent service");
    match run.turn().await {
        Err(ServiceError::ProgramHeld(said)) => assert_eq!(said, GONE),
        other => panic!("the message was not refused as held: {other:?}"),
    }
    assert!(fake.requests().is_empty(), "the turn never ran");
    assert!(fx.auth_log().is_empty(), "no check ran for it");
}

#[tokio::test]
async fn the_organization_is_read_as_the_sdk_spells_it_and_a_misspelling_shows_none() {
    let fx = must(Fx::start(Opts::default()).await, "the fixture");
    let organization = |row: SignIn| {
        row.agents
            .and_then(|agents| agents.account)
            .and_then(|account| account.organization)
    };
    // `orgName` is the SDK's spelling.
    fx.stand_in_says(
        r#"{"loggedIn": true, "authMethod": "claude.ai", "orgName": "Example Org", "subscriptionType": "max"}"#,
    );
    fx.check_claude().await;
    assert_eq!(
        organization(fx.row(ROW).await).as_deref(),
        Some("Example Org")
    );
    // Claude Code never prints `organization` (R3, part 2): it shows none.
    fx.stand_in_says(
        r#"{"loggedIn": true, "authMethod": "claude.ai", "organization": "Example Org"}"#,
    );
    fx.check_claude().await;
    assert_eq!(organization(fx.row(ROW).await), None);
}

#[tokio::test]
async fn a_removed_pointer_through_the_secrets_route_is_refused_with_the_gone_sentence() {
    let fx = must(
        Fx::start(Opts {
            secrets_choice: true,
            ..Opts::default()
        })
        .await,
        "the fixture",
    );
    fx.set_agent_env(&[(TOKEN_NAME, "tok-5ecret")]);
    let agent = must(
        Fx::open_agent(&fx.store, AgentProgram::ClaudeCode).await,
        "an open agent",
    );
    let env = fx.env_of(AgentProgram::ClaudeCode).await;
    assert_eq!(
        env.get(TOKEN_NAME).map(Secret::expose),
        Some("tok-5ecret"),
        "the pointer is there"
    );

    // A1's route removes it, as the app does; no file is edited by hand.
    let source: Arc<dyn AgentEnvSource> = Arc::new(fx.svc.clone());
    let app = must(
        fx.router_with(Some(fx.programs.clone()), Some(source)),
        "the router",
    );
    let (removed, body) = call(
        &app,
        Method::DELETE,
        &format!("/v1/secrets/agent-env/{TOKEN_NAME}"),
        Value::Null,
    )
    .await;
    assert_eq!(removed, 204, "{body}");

    let (status, code, message) = fx.message_answer(agent).await;
    assert_eq!((status, code.as_str()), (409, "program_held"));
    assert!(
        message.starts_with("the sign-in assigned to Claude Code cannot be found in Secrets"),
        "{message}"
    );
}
