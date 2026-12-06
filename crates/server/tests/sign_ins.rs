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

use std::fmt::Display;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use smithagents_core::agent::{Agent, AgentProgram, AgentState, Repo};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::palette::palette;
use smithagents_core::sign_ins::{SignIn, SignInState};
use smithagents_plugin_host::{CommandOverride, OverrideTo};
use smithagents_server::events::EventBus;
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{embedded_plugins, ManagerConfig, Origin, PluginManager};
use smithagents_server::programs::ProgramService;
use smithagents_server::secrets::SecretsService;
use smithagents_server::sign_ins::sources::DaemonSources;
use smithagents_server::sign_ins::SignInService;
use smithagents_server::store::Store;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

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
}

struct Fx {
    dir: TempDir,
    svc: SignInService,
    bus: EventBus,
    vault: FakeVault,
    records: PathBuf,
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
            Fx::open_codex_agent(&store).await?;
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
        let programs = ProgramService::new(manager.clone());
        let sources = DaemonSources::new(store, secrets, manager, programs, home);
        let svc = SignInService::new(Arc::new(sources), &bus, CancellationToken::new());
        Ok(Fx {
            dir,
            svc,
            bus,
            vault,
            records,
        })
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
            "export FAKE_CLAUDE_VERSION='2.1.332 (Claude Code)'\nexport FAKE_CLAUDE_AUTH_LOG={}\nexport FAKE_CLAUDE_AUTH_STATUS_FILE={}\n",
            sh_quoted(&records.join("auth.log")),
            sh_quoted(&status),
        );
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

    async fn open_codex_agent(store: &Store) -> Result<(), String> {
        let repo = Repo {
            id: RepoId::new(),
            path: "/path/to/repo".into(),
            source_control: None,
            created_at: Utc::now(),
        };
        store.insert_repo(&repo).await.map_err(|e| e.to_string())?;
        let agent = Agent {
            id: AgentId::new(),
            name: "codex-open".into(),
            color: palette()[0],
            repo_id: repo.id,
            worktree_path: "/path/to/repo".into(),
            branch: None,
            harness_session_id: None,
            state: AgentState::Working,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::Codex,
        };
        store.insert_agent(&agent).await.map_err(|e| e.to_string())
    }

    /// Each run of `claude auth`, its arguments joined by spaces.
    fn auth_log(&self) -> Vec<String> {
        fs::read_to_string(self.records.join("auth.log"))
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
    assert_eq!(fx.auth_log(), ["auth status --json"]);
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
    let said = logs().lines_with(&["provider:logtest-vault", "checked"]);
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
