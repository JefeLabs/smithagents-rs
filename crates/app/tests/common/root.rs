//! Helpers for the headless tests of the window's root view (`app_root`):
//! opening the root in a test window, a recording web engine, shells
//! with no daemon link (with fake tool commands too), and how the root
//! reaches another machine: never ([`no_remote`]), or through a scripted
//! remote ([`scripted_remote`]); and shells whose runtime on another machine
//! has a link over a scripted remote ([`linked_shells`]).

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::DateTime;
use futures::future::BoxFuture;
use gpui_kit::base::Root;
use gpui_kit::{
    px, size, App, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowHandle, WindowOptions,
};
use raw_window_handle::HasWindowHandle;
use smithagents_app::app_lock::LockState;
use smithagents_app::app_root::{
    AppRoot, AppRootOptions, RemoteFactory, RemoteOptions, ShellFactory,
};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::feedback::draft::DraftStore;
use smithagents_app::feedback::state::FeedbackOptions;
use smithagents_app::layout_store::LayoutStore;
use smithagents_app::link::LinkConfig;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{ShellOptions, TabHostFactory};
use smithagents_app::tabs::SharedHost;
use smithagents_app::workspace_vm::runtime_in_sentence;
use smithagents_app::workspaces::{Place, Runtime, RuntimeId, SshRuntime, Workspace, WorkspaceId};
use smithagents_center_host::{
    CenterTabHost, ExternalUrl, HostError, PageBoot, PixelRect, RecordingHost, TabId, TabSpec,
};
use smithagents_client::remote::{
    Bundle, BundleRoots, CheckReport, DaemonLog, Forward, MachineCheck, Remote, RemoteConfig,
    RemoteError, Route,
};
use smithagents_core::agent::Agent;
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use smithagents_theme::state::ThemeState;
use smithagents_theme::tokens::Appearance;

use super::remote::ScriptedRemote;
use super::sign_ins::FakeSignIns;
use super::tools::FakeTools;
use super::ui::{fake_connection, FakeAppearance};

/// Opens the root from `options` in a 1200x800 test window, after
/// `gpui_kit::init`, `smithagents_app::shell::init` and
/// `smithagents_app::app_root::init`, as the app does.
pub fn open_root(
    cx: &mut TestAppContext,
    options: AppRootOptions,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    open_root_sized(cx, options, (1200., 800.))
}

/// [`open_root`] in a test window of `(width, height)`. The root is told
/// what the app's start would tell it of the app home's lock: that this
/// process holds it, or, with `list_read_only`, that another one does.
pub fn open_root_sized(
    cx: &mut TestAppContext,
    options: AppRootOptions,
    size: (f32, f32),
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    let lock = if options.list_read_only {
        LockState::Elsewhere
    } else {
        LockState::Held
    };
    open_root_told(cx, options, size, Some(lock))
}

/// [`open_root_sized`], the root told `lock` of the app home's lock as it is
/// built, or, with `None`, never told anything: the one place a test's root
/// learns of the lock.
pub fn open_root_told(
    cx: &mut TestAppContext,
    options: AppRootOptions,
    (width, height): (f32, f32),
    lock: Option<LockState>,
) -> (WindowHandle<Root>, Entity<AppRoot>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        smithagents_app::shell::init(cx);
        smithagents_app::app_root::init(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(width), px(height)),
        };
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let (window, root) = gpui_kit::open_window(window_options, cx, |window, cx| {
            cx.new(|cx| {
                let mut root = AppRoot::new(options, window, cx);
                if let Some(lock) = lock {
                    root.lock_is(lock, cx);
                }
                root
            })
        })
        .expect("open the root window");
        (window.downcast::<Root>().expect("Base Root"), root)
    })
}

/// A counting engine factory over a shared [`RecordingHost`]: (factory,
/// host, times built).
pub fn recording_engine() -> (TabHostFactory, Rc<RefCell<RecordingHost>>, Rc<Cell<usize>>) {
    engine_on(RecordingHost::default())
}

/// A counting engine factory over `host`, shared: (factory, host, times
/// built).
pub fn engine_on<H: CenterTabHost + 'static>(
    host: H,
) -> (TabHostFactory, Rc<RefCell<H>>, Rc<Cell<usize>>) {
    let host = SharedHost::new(host);
    let handle = host.handle();
    let built = Rc::new(Cell::new(0));
    let count = built.clone();
    let factory: TabHostFactory = Box::new(move |_: &mut App| {
        count.set(count.get() + 1);
        Box::new(host) as Box<dyn CenterTabHost>
    });
    (factory, handle, built)
}

/// A shell factory with no link: each shell is connected (a Snapshot with
/// `agents(folder)`, then Connected), answers [`fake_connection`], sees a
/// dark [`FakeAppearance`], keeps its layout in `app_home` and its
/// `app-state.json` and draft in its folder. The Vec lists the folders it
/// was asked for, in order.
pub fn offline_shells(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> (ShellFactory, Rc<RefCell<Vec<PathBuf>>>) {
    let (factory, folders, _) = offline_shells_asked(app_home, agents);
    (factory, folders)
}

/// What a shell factory was asked for, in order.
pub type Asked<T> = Rc<RefCell<Vec<T>>>;

/// [`offline_shells`], and the Workspaces it was asked for, in order.
pub fn offline_shells_asked(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> (ShellFactory, Asked<PathBuf>, Asked<Workspace>) {
    let (factory, folders, workspaces, _) = offline_shells_recording(app_home, agents);
    (factory, folders, workspaces)
}

/// [`offline_shells`], and the Workspace's id and the runtime's it was asked
/// for, in order.
pub fn offline_shells_at(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> (ShellFactory, Asked<(WorkspaceId, RuntimeId)>) {
    let (factory, _, _, at) = offline_shells_recording(app_home, agents);
    (factory, at)
}

/// A shell factory with what it was asked for, in order: the folders, the
/// Workspaces, and the Workspace's and the runtime's ids.
type Recording = (
    ShellFactory,
    Asked<PathBuf>,
    Asked<Workspace>,
    Asked<(WorkspaceId, RuntimeId)>,
);

/// What every factory above records.
fn offline_shells_recording(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> Recording {
    let folders = Rc::new(RefCell::new(Vec::new()));
    let workspaces = Rc::new(RefCell::new(Vec::new()));
    let at: Asked<(WorkspaceId, RuntimeId)> = Rc::default();
    let (asked, asked_for, asked_at) = (folders.clone(), workspaces.clone(), at.clone());
    let app_home = app_home.to_owned();
    let factory: ShellFactory = Box::new(
        move |workspace: &Workspace, runtime: &Runtime, folder: &Path| {
            asked.borrow_mut().push(folder.to_owned());
            asked_for.borrow_mut().push(workspace.clone());
            asked_at
                .borrow_mut()
                .push((workspace.id.clone(), runtime.id.clone()));
            let mut model = ShellModel::new();
            model.apply(Action::Snapshot {
                agents: agents(folder),
                repos: vec![],
                latest_seq: 1,
            });
            model.apply(Action::ConnectionChanged(Connection::Connected));
            ShellOptions {
                model,
                layout: Some(LayoutStore::new(&app_home)),
                app_state: Some(AppStateStore::for_runtime(
                    folder,
                    &workspace.id,
                    &runtime.id,
                )),
                system_appearance: Some(FakeAppearance::new(Appearance::Dark)),
                connection_info: Some(fake_connection()),
                feedback: Some(FeedbackOptions {
                    store: Some(DraftStore::new(folder)),
                    ..Default::default()
                }),
                ..Default::default()
            }
        },
    );
    (factory, folders, workspaces, at)
}

/// `offline_shells`' options with the model left Connecting and, for a runtime on another
/// machine, a link over `link_remote` (backoff 10 ms to 50 ms): a test sees the link ask.
///
/// A runtime on this computer gets no link. The link's thread asks
/// `link_remote` and nothing else: no `ssh` runs.
pub fn linked_shells(app_home: &Path, link_remote: Arc<ScriptedRemote>) -> ShellFactory {
    let (mut offline, _) = offline_shells(app_home, |_| vec![]);
    Box::new(
        move |workspace: &Workspace, runtime: &Runtime, folder: &Path| {
            let link = Some(runtime)
                .filter(|runtime| matches!(runtime.place, Place::Ssh(_)))
                .map(|runtime| {
                    let mut link = LinkConfig::remote(
                        link_remote.clone(),
                        runtime_in_sentence(runtime),
                        DaemonVersion::this_build().version,
                    );
                    link.backoff_min = Duration::from_millis(10);
                    link.backoff_max = Duration::from_millis(50);
                    link
                });
            ShellOptions {
                model: ShellModel::new(),
                link,
                ..offline(workspace, runtime, folder)
            }
        },
    )
}

/// When the clock of the shells [`offline_shells_with_tools`] builds stands.
pub const TOOLS_NOW: &str = "2026-11-29T12:00:00Z";

/// The tool commands of each shell [`offline_shells_with_tools`] built, in
/// the order it built them.
pub type BuiltTools = Rc<RefCell<Vec<Rc<FakeTools>>>>;

/// [`offline_shells`], each shell's tool commands a [`FakeTools`] of its own
/// and its clock fixed at [`TOOLS_NOW`]; the third value lists the
/// `FakeTools` in the order the shells were built.
pub fn offline_shells_with_tools(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> (ShellFactory, Rc<RefCell<Vec<PathBuf>>>, BuiltTools) {
    let (mut offline, folders) = offline_shells(app_home, agents);
    let built: BuiltTools = Rc::default();
    let tools = built.clone();
    let factory: ShellFactory = Box::new(
        move |workspace: &Workspace, runtime: &Runtime, folder: &Path| {
            let commands = Rc::new(FakeTools::default());
            tools.borrow_mut().push(commands.clone());
            ShellOptions {
                tool_commands: Some(commands),
                clock: Some(Rc::new(|| {
                    DateTime::parse_from_rfc3339(TOOLS_NOW).expect("a fixed time")
                })),
                ..offline(workspace, runtime, folder)
            }
        },
    );
    (factory, folders, built)
}

/// When the clock of the shells [`offline_shells_with_sign_ins`] builds
/// stands: the sign-in fixtures' now.
pub const SIGN_INS_NOW: &str = "2026-12-07T10:00:00Z";

/// The sign-in commands of each shell [`offline_shells_with_sign_ins`] built,
/// in the order it built them.
pub type BuiltSignIns = Rc<RefCell<Vec<Rc<FakeSignIns>>>>;

/// [`offline_shells_with_tools`]' twin: each shell's sign-in commands a
/// [`FakeSignIns`] of its own, its clock fixed at the sign-in fixtures' now
/// ([`SIGN_INS_NOW`]); the third value lists the `FakeSignIns` in the order
/// the shells were built.
pub fn offline_shells_with_sign_ins(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> (ShellFactory, Rc<RefCell<Vec<PathBuf>>>, BuiltSignIns) {
    let (mut offline, folders) = offline_shells(app_home, agents);
    let built: BuiltSignIns = Rc::default();
    let sign_ins = built.clone();
    let factory: ShellFactory = Box::new(
        move |workspace: &Workspace, runtime: &Runtime, folder: &Path| {
            let commands = Rc::new(FakeSignIns::default());
            sign_ins.borrow_mut().push(commands.clone());
            ShellOptions {
                sign_in_commands: Some(commands),
                clock: Some(Rc::new(|| {
                    DateTime::parse_from_rfc3339(SIGN_INS_NOW)
                        .unwrap_or_else(|e| panic!("a fixed time: {e}"))
                })),
                ..offline(workspace, runtime, folder)
            }
        },
    );
    (factory, folders, built)
}

/// [`offline_shells_at`]'s twin with [`offline_shells_with_sign_ins`]'
/// sign-in commands and clock; the third value lists the `FakeSignIns` in
/// the order the shells were built.
pub fn offline_shells_at_with_sign_ins(
    app_home: &Path,
    agents: impl Fn(&Path) -> Vec<Agent> + 'static,
) -> (ShellFactory, Asked<(WorkspaceId, RuntimeId)>, BuiltSignIns) {
    let (mut offline, _, _, at) = offline_shells_recording(app_home, agents);
    let built: BuiltSignIns = Rc::default();
    let sign_ins = built.clone();
    let factory: ShellFactory = Box::new(
        move |workspace: &Workspace, runtime: &Runtime, folder: &Path| {
            let commands = Rc::new(FakeSignIns::default());
            sign_ins.borrow_mut().push(commands.clone());
            ShellOptions {
                sign_in_commands: Some(commands),
                clock: Some(Rc::new(|| {
                    DateTime::parse_from_rfc3339(SIGN_INS_NOW)
                        .unwrap_or_else(|e| panic!("a fixed time: {e}"))
                })),
                ..offline(workspace, runtime, folder)
            }
        },
    );
    (factory, at, built)
}

/// A factory whose Remote answers every call SshMissing and runs nothing
/// (its check of the machine never calls `connected`); bundles: `own` None,
/// `daemons_dir` <scratch>/daemons.
pub fn no_remote(scratch: &Path) -> RemoteOptions {
    let ssh_program = scratch.join("no-ssh");
    let remotes: RemoteFactory = Box::new(move |ssh: &SshRuntime| {
        Arc::new(NoRemote {
            config: ssh.remote_config(&ssh_program),
        }) as Arc<dyn Remote>
    });
    RemoteOptions {
        remotes,
        bundles: BundleRoots {
            own: None,
            daemons_dir: scratch.join("daemons"),
        },
    }
}

/// A factory giving `remote` for every runtime, recording the runtimes it
/// was asked for; bundles `daemons_with_bundle(scratch)`. (A test names this
/// alias `common::root::Asked` and test-support's enum
/// `common::remote::Asked`, each by its path.)
pub fn scripted_remote(
    scratch: &Path,
    remote: Arc<ScriptedRemote>,
) -> (RemoteOptions, Asked<SshRuntime>) {
    let asked: Asked<SshRuntime> = Rc::default();
    let asked_for = asked.clone();
    let remotes: RemoteFactory = Box::new(move |ssh: &SshRuntime| {
        asked_for.borrow_mut().push(ssh.clone());
        remote.clone() as Arc<dyn Remote>
    });
    let options = RemoteOptions {
        remotes,
        bundles: daemons_with_bundle(scratch),
    };
    (options, asked)
}

/// <scratch>/daemons with a `linux-x86_64` bundle: a stand-in `smithagentsd`
/// of 4 bytes and an empty `plugins/` (what `machine_check` reports needs
/// it).
pub fn daemons_with_bundle(scratch: &Path) -> BundleRoots {
    let daemons_dir = scratch.join("daemons");
    let bundle = daemons_dir.join("linux-x86_64");
    fs::create_dir_all(bundle.join("plugins")).unwrap();
    fs::write(bundle.join("smithagentsd"), b"stub").unwrap();
    BundleRoots {
        own: None,
        daemons_dir,
    }
}

/// A [`Remote`] that answers every call [`RemoteError::SshMissing`] and runs
/// nothing.
struct NoRemote {
    config: RemoteConfig,
}

/// SshMissing, at once.
fn ssh_missing<'a, T: Send + 'a>() -> BoxFuture<'a, Result<T, RemoteError>> {
    Box::pin(async { Err(RemoteError::SshMissing) })
}

impl Remote for NoRemote {
    fn config(&self) -> &RemoteConfig {
        &self.config
    }

    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
        ssh_missing()
    }

    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        ssh_missing()
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        ssh_missing()
    }

    fn forward(&self, _remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        ssh_missing()
    }

    fn copy<'a>(
        &'a self,
        _bundle: &'a Bundle,
        _expected: &'a DaemonVersion,
        _progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>> {
        ssh_missing()
    }

    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        ssh_missing()
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>> {
        ssh_missing()
    }

    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>> {
        ssh_missing()
    }

    fn check_machine<'a>(
        &'a self,
        _connected: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>> {
        ssh_missing()
    }

    fn ask_running<'a>(
        &'a self,
        _info: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        ssh_missing()
    }
}

/// A web engine with no window to draw in: its `attach` fails with
/// `HostError::Engine("no window")`. Every call is recorded.
#[derive(Default)]
pub struct NoWindowHost(pub RecordingHost);

impl CenterTabHost for NoWindowHost {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.0.attach(window)?;
        Err(HostError::Engine("no window".into()))
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        self.0.open(spec, boot)
    }
    fn close(&mut self, id: TabId) {
        self.0.close(id)
    }
    fn show(&mut self, id: TabId) {
        self.0.show(id)
    }
    fn set_bounds(&mut self, rect: PixelRect) {
        self.0.set_bounds(rect)
    }
    fn push_theme(&mut self, state: &ThemeState) {
        self.0.push_theme(state)
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        self.0.open_external(url)
    }
    fn shutdown(&mut self) {
        self.0.shutdown()
    }
}
