//! The sandbox service: each tool's state, held and read, and what it runs.
//! The test adapter stands in for every tool. A stand-in `box` that would
//! write `ran` is given by a flag, and no test ends with `ran` written. Every
//! plugin manager's finder reads an empty folder of the test's own.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::sandbox::{self, SandboxKind, SandboxSettings, SandboxState, SandboxStatus};
use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo, StaticSecrets};
use smithagents_plugin_protocol::Manifest;
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
};
use smithagents_server::programs::{ProgramService, REFUSES_FOR, USABLE_FOR};
use smithagents_server::sandbox::fake::{FakeCall, FakeSandbox};
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::service::{
    does_not_guard, not_provided, turned_off, SandboxConfig, SandboxService,
};
use smithagents_server::sandbox::{SandboxAdapters, SandboxCode, ToolAnswer};
use smithagents_server::store::Store;
use tempfile::TempDir;

use common::sandbox::{box_words, canary, STRANDS_BOX_MANIFEST};

const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";

/// What a test holds: the service over one manager, the test adapter, and the
/// folders. `bin` holds the canary `box` that a flag names.
struct Rig {
    service: SandboxService,
    fake: Arc<FakeSandbox>,
    plugins: PluginManager,
    store: Store,
    bin: TempDir,
    _empty: TempDir,
}

impl Rig {
    /// The canary's file: what the flag gives.
    fn tool(&self) -> PathBuf {
        self.bin.path().join("box")
    }

    /// Whether the canary ran.
    fn ran(&self) -> bool {
        self.bin.path().join("ran").exists()
    }
}

/// How a rig differs from the usual one.
struct Setup {
    guarded: bool,
    /// The flag's file: the canary by default; `None` gives no flag.
    flag: Option<Flag>,
    machine: Machine,
    /// The folders the lookup searches: `bin` by default.
    dirs: Option<Vec<PathBuf>>,
    /// The provider's manifest: Strands Box's by default.
    manifest: Option<String>,
}

enum Flag {
    Canary,
    File(PathBuf),
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            guarded: true,
            flag: Some(Flag::Canary),
            machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true),
            dirs: None,
            manifest: None,
        }
    }
}

fn a_folder() -> TempDir {
    TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"))
}

/// A manager over the Strands Box manifest, whose finder reads `empty` only.
async fn manager(store: &Store, empty: &TempDir, manifest: &str) -> PluginManager {
    let plugin = LoadedPlugin {
        manifest: Manifest::parse(manifest)
            .unwrap_or_else(|e| panic!("the manifest is not valid: {e}")),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::ManifestOnly),
        icons: Vec::new(),
        notes: Vec::new(),
    };
    let config = ManagerConfig {
        isolation_adapters: vec![box_words()],
        commands: CommandFinder::new(vec![empty.path().to_path_buf()]),
        ..ManagerConfig::default()
    };
    PluginManager::start(
        store.clone(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        vec![plugin],
        config,
    )
    .await
    .unwrap_or_else(|e| panic!("the manager did not start: {e}"))
}

async fn rig(setup: Setup) -> Rig {
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let (bin, empty) = (a_folder(), a_folder());
    canary(bin.path(), "box");
    let manifest = setup.manifest.as_deref().unwrap_or(STRANDS_BOX_MANIFEST);
    let plugins = manager(&store, &empty, manifest).await;
    let fake = Arc::new(FakeSandbox::new());
    let adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, fake.clone());
    let dirs = setup.dirs.unwrap_or_else(|| vec![bin.path().to_path_buf()]);
    let to = match setup.flag {
        Some(Flag::Canary) => Some(OverrideTo::Path(bin.path().join("box"))),
        Some(Flag::File(file)) => Some(OverrideTo::Path(file)),
        None => None,
    };
    let flags: BTreeMap<_, _> = to
        .into_iter()
        .map(|to| {
            let over = CommandOverride {
                flag: "--box-bin".to_owned(),
                to,
            };
            (SandboxKind::StrandsBox, over)
        })
        .collect();
    let service = SandboxService::new(
        SandboxConfig {
            adapters,
            dirs,
            flags,
            guarded: setup.guarded,
            machine: setup.machine,
            home: Some("/path/to/home".into()),
        },
        plugins.clone(),
        store.clone(),
    );
    Rig {
        service,
        fake,
        plugins,
        store,
        bin,
        _empty: empty,
    }
}

/// The stored defaults give `kind` as the default sandbox.
async fn want(store: &Store, kind: SandboxKind) {
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            sandbox: SandboxSettings {
                default: Some(kind),
                ..SandboxSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("the defaults were not stored: {e}"));
}

/// The one status a rig lists.
fn only(statuses: Vec<SandboxStatus>) -> SandboxStatus {
    let mut statuses = statuses.into_iter();
    match (statuses.next(), statuses.next()) {
        (Some(one), None) => one,
        _ => panic!("one tool is listed"),
    }
}

#[tokio::test]
async fn nothing_wanted_checks_nothing() {
    let rig = rig(Setup::default()).await;
    for statuses in [rig.service.status(), rig.service.check().await] {
        let status = only(statuses);
        assert_eq!(status.provider, SandboxKind::StrandsBox);
        assert_eq!(status.state, SandboxState::Unknown);
        assert_eq!(
            (status.version, status.path, status.sentence),
            (None, None, None)
        );
    }
    assert!(rig.fake.calls().is_empty());
    assert!(!rig.ran());
}

#[tokio::test]
async fn a_wanted_tool_is_checked_on_check_and_held() {
    let rig = rig(Setup::default()).await;
    want(&rig.store, SandboxKind::StrandsBox).await;
    let checked = only(rig.service.check().await);
    assert_eq!(checked.state, SandboxState::Ready);
    assert_eq!(checked.version.as_deref(), Some("1.0.0"));
    assert_eq!(checked.path.map(PathBuf::from), Some(rig.tool()));
    assert_eq!(checked.sentence, None);
    assert_eq!(rig.fake.calls(), [FakeCall::Check]);
    let held = only(rig.service.status());
    assert_eq!(held.state, SandboxState::Ready);
    assert_eq!(held.version.as_deref(), Some("1.0.0"));
    assert_eq!(rig.fake.calls(), [FakeCall::Check], "a read runs nothing");
    assert!(!rig.ran());
}

#[tokio::test]
async fn ready_runs_the_tool_whether_wanted_or_not() {
    let rig = rig(Setup::default()).await;
    // No default and no agent: nothing is wanted, and `ready` checks the tool anyway.
    assert!(rig.service.ready(SandboxKind::StrandsBox).await.is_ok());
    assert_eq!(rig.fake.calls(), [FakeCall::Check]);
    assert!(!rig.ran());
}

#[tokio::test]
async fn ready_uses_a_young_answer_and_refuses_on_a_very_young_one() {
    let rig = rig(Setup::default()).await;
    rig.fake.answering(ToolAnswer {
        state: SandboxState::TooOld,
        version: Some("0.3.1".to_owned()),
        warnings: Vec::new(),
    });
    let sentence = "Strands Box 0.3.1 is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.";
    let refused = match rig.service.ready(SandboxKind::StrandsBox).await {
        Ok(_) => panic!("a tool that is too old is not ready"),
        Err(refused) => refused,
    };
    assert_eq!(refused.code, SandboxCode::Unavailable);
    assert_eq!(refused.sentence, sentence);
    // From here the clock moves only when the test moves it.
    tokio::time::pause();
    let again = rig.service.ready(SandboxKind::StrandsBox).await;
    assert!(matches!(&again, Err(r) if r.sentence == sentence));
    assert_eq!(rig.fake.calls(), [FakeCall::Check], "no second check");
    let held = only(rig.service.status());
    assert_eq!(held.state, SandboxState::TooOld);
    assert_eq!(held.sentence.as_deref(), Some(sentence));

    // The tool is upgraded; the refusal is kept only while it is very young.
    rig.fake.answering(ToolAnswer {
        state: SandboxState::Ready,
        version: Some("0.3.3".to_owned()),
        warnings: Vec::new(),
    });
    tokio::time::advance(REFUSES_FOR).await;
    let ready = match rig.service.ready(SandboxKind::StrandsBox).await {
        Ok(ready) => ready,
        Err(refused) => panic!("the tool is ready now: {}", refused.sentence),
    };
    assert_eq!(ready.provider.kind, SandboxKind::StrandsBox);
    assert_eq!(ready.file, rig.tool());
    assert_eq!(rig.fake.calls().len(), 2);
    // A ready answer is used while it is younger than USABLE_FOR.
    tokio::time::advance(USABLE_FOR - Duration::from_secs(1)).await;
    assert!(rig.service.ready(SandboxKind::StrandsBox).await.is_ok());
    assert_eq!(rig.fake.calls().len(), 2, "a young answer is used");
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(rig.service.ready(SandboxKind::StrandsBox).await.is_ok());
    assert_eq!(rig.fake.calls().len(), 3, "an old answer is checked again");
    assert!(!rig.ran());
}

/// The sentence `ready` refuses with, the state it holds after, and no call.
async fn refused_with(rig: &Rig, state: SandboxState) -> String {
    let refused = match rig.service.ready(SandboxKind::StrandsBox).await {
        Ok(_) => panic!("the tool is not ready"),
        Err(refused) => refused,
    };
    assert_eq!(refused.code, SandboxCode::Unavailable);
    let held = only(rig.service.status());
    assert_eq!(held.state, state);
    assert_eq!(held.sentence.as_deref(), Some(refused.sentence.as_str()));
    assert!(rig.fake.calls().is_empty(), "the tool was not asked");
    assert!(!rig.ran());
    refused.sentence
}

#[tokio::test]
async fn the_states_decided_before_the_tool_runs() {
    // The guard, with no flag.
    let guarded = rig(Setup {
        flag: None,
        ..Setup::default()
    })
    .await;
    let said = refused_with(&guarded, SandboxState::Guarded).await;
    assert_eq!(said, sandbox::GUARDED);

    // No guard, and the folders hold no tool.
    let empty = a_folder();
    let missing = rig(Setup {
        guarded: false,
        flag: None,
        dirs: Some(vec![empty.path().to_path_buf()]),
        ..Setup::default()
    })
    .await;
    let said = refused_with(&missing, SandboxState::NotInstalled).await;
    assert_eq!(said, sandbox::not_installed(SandboxKind::StrandsBox));

    // A flag whose file is a folder.
    let folder = a_folder();
    let flagged = rig(Setup {
        flag: Some(Flag::File(folder.path().to_path_buf())),
        ..Setup::default()
    })
    .await;
    let said = refused_with(&flagged, SandboxState::FileUnusable).await;
    assert_eq!(
        said,
        sandbox::file_unusable(
            SandboxKind::StrandsBox,
            &folder.path().display().to_string()
        )
    );

    // A machine Strands Box does not run on.
    let intel = rig(Setup {
        machine: Machine::read("macos", "x86_64", None, None, false),
        ..Setup::default()
    })
    .await;
    let said = refused_with(&intel, SandboxState::UnsupportedMachine).await;
    assert_eq!(
        said,
        sandbox::unsupported_machine(SandboxKind::StrandsBox, "an Intel Mac")
    );
}

#[tokio::test]
async fn the_tool_s_own_states_have_their_sentences() {
    for (state, sentence) in [
        (SandboxState::NotSignedIn, sandbox::NOT_SIGNED_IN),
        (SandboxState::NeedsPolicy, sandbox::NEEDS_POLICY),
    ] {
        let rig = rig(Setup::default()).await;
        rig.fake.answering(ToolAnswer {
            state,
            version: Some("1.0.0".to_owned()),
            warnings: vec!["a warning".to_owned()],
        });
        let refused = match rig.service.ready(SandboxKind::StrandsBox).await {
            Ok(_) => panic!("{state:?} is not ready"),
            Err(refused) => refused,
        };
        assert_eq!(refused.sentence, sentence);
        let held = only(rig.service.status());
        assert_eq!(held.state, state);
        assert_eq!(held.version.as_deref(), Some("1.0.0"));
        assert_eq!(held.path.map(PathBuf::from), Some(rig.tool()));
        assert_eq!(held.warnings, ["a warning"]);
        assert!(!rig.ran());
    }
}

#[tokio::test]
async fn an_answer_the_tool_does_not_decide_is_held_as_unknown() {
    let rig = rig(Setup::default()).await;
    // No adapter answers a state the lookup or the machine decides.
    rig.fake.answering(ToolAnswer {
        state: SandboxState::Guarded,
        version: None,
        warnings: Vec::new(),
    });
    let refused = match rig.service.ready(SandboxKind::StrandsBox).await {
        Ok(_) => panic!("an answer that is not ready"),
        Err(refused) => refused,
    };
    assert_eq!(refused.code, SandboxCode::Unavailable);
    assert_eq!(
        refused.sentence,
        "Strands Box could not be checked. Press Check."
    );
    assert_ne!(refused.sentence, not_provided(SandboxKind::StrandsBox));
    assert_eq!(only(rig.service.status()).state, SandboxState::Unknown);
    assert!(!rig.ran());
}

#[tokio::test]
async fn a_too_old_answer_keeps_its_state_with_what_is_known() {
    let without_minimum = STRANDS_BOX_MANIFEST.replace("min_version = \"0.3.3\"\n", "");
    assert_ne!(without_minimum, STRANDS_BOX_MANIFEST);
    let cases = [
        (
            None,
            Some("0.3.1"),
            "Strands Box 0.3.1 is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.",
        ),
        (
            None,
            None,
            "Strands Box is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.",
        ),
        (
            Some(without_minimum.clone()),
            Some("0.3.1"),
            "Strands Box 0.3.1 is older than SmithAgents needs. Upgrade it in a terminal, then press Check.",
        ),
        (
            Some(without_minimum),
            None,
            "Strands Box is older than SmithAgents needs. Upgrade it in a terminal, then press Check.",
        ),
    ];
    for (manifest, version, sentence) in cases {
        let rig = rig(Setup {
            manifest,
            ..Setup::default()
        })
        .await;
        rig.fake.answering(ToolAnswer {
            state: SandboxState::TooOld,
            version: version.map(str::to_owned),
            warnings: Vec::new(),
        });
        let refused = match rig.service.ready(SandboxKind::StrandsBox).await {
            Ok(_) => panic!("a tool that is too old is not ready"),
            Err(refused) => refused,
        };
        assert_eq!(refused.code, SandboxCode::Unavailable);
        assert_eq!(refused.sentence, sentence);
        let held = only(rig.service.status());
        assert_eq!(held.state, SandboxState::TooOld);
        assert_eq!(held.sentence.as_deref(), Some(sentence));
        assert!(!rig.ran());
    }
}

#[tokio::test]
async fn a_turned_off_or_unprovided_tool_is_refused_with_its_sentence() {
    let rig = rig(Setup::default()).await;
    rig.plugins
        .set_enabled("strands-box", false)
        .await
        .unwrap_or_else(|e| panic!("the plugin was not turned off: {e}"));
    let refused = match rig.service.ready(SandboxKind::StrandsBox).await {
        Ok(_) => panic!("a turned-off tool is not ready"),
        Err(refused) => refused,
    };
    assert_eq!(refused.code, SandboxCode::Unavailable);
    assert_eq!(refused.sentence, "Strands Box is turned off in Plugins.");
    assert_eq!(refused.sentence, turned_off(SandboxKind::StrandsBox));
    assert!(
        rig.fake.calls().is_empty(),
        "a turned-off tool is not checked"
    );
    // A turned-off tool is listed, unknown, and never checked.
    want(&rig.store, SandboxKind::StrandsBox).await;
    let status = only(rig.service.check().await);
    assert_eq!(status.state, SandboxState::Unknown);
    assert!(rig.fake.calls().is_empty());

    let refused = match rig.service.provided(SandboxKind::DockerSandboxes) {
        Ok(_) => panic!("no plugin provides it"),
        Err(refused) => refused,
    };
    assert_eq!(refused.code, SandboxCode::Unavailable);
    assert_eq!(
        refused.sentence,
        "Docker Sandboxes is not available on this runtime."
    );
    assert_eq!(refused.sentence, not_provided(SandboxKind::DockerSandboxes));
    assert!(rig
        .service
        .ready(SandboxKind::DockerSandboxes)
        .await
        .is_err());
    assert!(rig.service.provided(SandboxKind::StrandsBox).is_ok());
    assert!(!rig.ran());
}

#[test]
fn the_sentence_of_a_provider_that_does_not_guard_the_isolation() {
    use smithagents_core::agent::Isolation;
    assert_eq!(
        does_not_guard(SandboxKind::StrandsBox, Isolation::Worktree),
        "Strands Box does not guard a worktree agent here. Choose no sandbox."
    );
    assert_eq!(
        does_not_guard(SandboxKind::DockerSandboxes, Isolation::Folder),
        "Docker Sandboxes does not guard a folder agent here. Choose no sandbox."
    );
}

#[tokio::test]
async fn the_programs_status_carries_the_sandboxes() {
    let rig = rig(Setup::default()).await;
    want(&rig.store, SandboxKind::StrandsBox).await;
    let programs = ProgramService::new(rig.plugins.clone()).with_sandboxes(rig.service.clone());
    assert!(programs.sandboxes().is_some());
    assert_eq!(programs.status().await.sandboxes, rig.service.status());
    assert_eq!(rig.fake.calls().len(), 0, "a read runs nothing");

    let git_dir = a_folder();
    let git = smithagents_test_support::shell_script(
        &git_dir.path().join("git"),
        "echo 'git version 2.47.1'",
    );
    let checked = smithagents_server::git::with_git_program(git, programs.check()).await;
    assert_eq!(checked.sandboxes.len(), 1);
    assert_eq!(checked.sandboxes[0].state, SandboxState::Ready);
    assert_eq!(checked.sandboxes, rig.service.status());
    assert_eq!(rig.fake.calls(), [FakeCall::Check]);

    // A service without one lists none.
    let without = ProgramService::new(rig.plugins.clone());
    assert!(without.sandboxes().is_none());
    assert!(without.status().await.sandboxes.is_empty());
    assert!(!rig.ran());
}
