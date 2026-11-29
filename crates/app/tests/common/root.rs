//! Helpers for the headless tests of the window's root view (`app_root`):
//! opening the root in a test window, a recording web engine, and shells
//! with no daemon link (with fake tool commands too).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chrono::DateTime;
use gpui_kit::base::Root;
use gpui_kit::{
    px, size, App, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowHandle, WindowOptions,
};
use raw_window_handle::HasWindowHandle;
use smithagents_app::app_root::{AppRoot, AppRootOptions, ShellFactory};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::feedback::draft::DraftStore;
use smithagents_app::feedback::state::FeedbackOptions;
use smithagents_app::layout_store::LayoutStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{ShellOptions, TabHostFactory};
use smithagents_app::tabs::SharedHost;
use smithagents_app::workspaces::Workspace;
use smithagents_center_host::{
    CenterTabHost, ExternalUrl, HostError, PageBoot, PixelRect, RecordingHost, TabId, TabSpec,
};
use smithagents_core::agent::Agent;
use smithagents_theme::state::ThemeState;
use smithagents_theme::tokens::Appearance;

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

/// [`open_root`] in a test window of `(width, height)`.
pub fn open_root_sized(
    cx: &mut TestAppContext,
    options: AppRootOptions,
    (width, height): (f32, f32),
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
            cx.new(|cx| AppRoot::new(options, window, cx))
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
    let folders = Rc::new(RefCell::new(Vec::new()));
    let workspaces = Rc::new(RefCell::new(Vec::new()));
    let (asked, asked_for) = (folders.clone(), workspaces.clone());
    let app_home = app_home.to_owned();
    let factory: ShellFactory = Box::new(move |workspace: &Workspace, folder: &Path| {
        asked.borrow_mut().push(folder.to_owned());
        asked_for.borrow_mut().push(workspace.clone());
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
            app_state: Some(AppStateStore::new(folder)),
            system_appearance: Some(FakeAppearance::new(Appearance::Dark)),
            connection_info: Some(fake_connection()),
            feedback: Some(FeedbackOptions {
                store: Some(DraftStore::new(folder)),
                ..Default::default()
            }),
            ..Default::default()
        }
    });
    (factory, folders, workspaces)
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
    let factory: ShellFactory = Box::new(move |workspace: &Workspace, folder: &Path| {
        let commands = Rc::new(FakeTools::default());
        tools.borrow_mut().push(commands.clone());
        ShellOptions {
            tool_commands: Some(commands),
            clock: Some(Rc::new(|| {
                DateTime::parse_from_rfc3339(TOOLS_NOW).expect("a fixed time")
            })),
            ..offline(workspace, folder)
        }
    });
    (factory, folders, built)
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
