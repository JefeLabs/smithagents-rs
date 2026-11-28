//! The main window's root view, [`AppRoot`], above the shell.
//!
//! It owns the window's one web engine ([`Engine`]): it builds the engine
//! once, as the root is built, attaches it to the window once and shuts it
//! down once, when the window closes or the app quits, after the shell. The engine therefore
//! outlives the shell, which reaches it through its own
//! [`ShellTabs`](crate::engine::ShellTabs) and closes only its own tabs when
//! it shuts down.
//!
//! The root reads the list of Workspaces from the app home
//! ([`WorkspacesStore`]), builds the one [`Shell`] for the Workspace opened
//! at launch ([`WorkspaceList::at_launch`]) from its [`ShellFactory`], with
//! that Workspace's folder and name, and draws it at full size. Launching
//! writes nothing. A list that could not be read is said in the shell's status
//! bar, and stays there when the connection comes up.

use std::path::{Path, PathBuf};

use gpui_kit::{
    div, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window,
};
use smithagents_center_host::CenterTabHost;

use crate::engine::Engine;
use crate::shell::{Shell, ShellOptions, TabHostFactory};
use crate::tabs::PlaceholderHost;
use crate::view_models::StatusMessage;
use crate::workspaces::{
    workspace_folder, LoadedList, WorkspaceId, WorkspaceList, WorkspacesStore,
};

/// Builds the options of the shell for the Workspace whose folder on this
/// computer is given (its daemon home and the folder of its app files).
pub type ShellFactory = Box<dyn FnMut(&Path) -> ShellOptions>;

/// How to build an [`AppRoot`].
pub struct AppRootOptions {
    /// Where the app keeps its files: the list of Workspaces, and every
    /// Workspace's folder ([`workspace_folder`]).
    pub app_home: PathBuf,
    /// Builds the engine, once, as the root is built; `None` is
    /// [`PlaceholderHost`].
    pub tab_host: Option<TabHostFactory>,
    /// Builds the shell's options; the root puts the shell on its engine
    /// (it replaces their `tab_host`) and names the Workspace (their
    /// `workspace_name`).
    pub shells: ShellFactory,
}

/// The main window's root view: the engine, the list of Workspaces, and the
/// one shell, for the open Workspace.
pub struct AppRoot {
    engine: Engine,
    shell: Entity<Shell>,
    /// The one writer of the list's file: only the store that loaded the
    /// list may save it.
    #[expect(dead_code, reason = "nothing changes the list yet")]
    store: WorkspacesStore,
    list: WorkspaceList,
    /// The Workspace the shell is for.
    open_id: WorkspaceId,
    _subscriptions: Vec<Subscription>,
}

impl AppRoot {
    /// Builds the engine from `options.tab_host` and attaches it to `window`,
    /// loads the list of Workspaces from the app home, then builds the shell
    /// from `options.shells` for the Workspace opened at launch, on the
    /// engine. A notice from loading the list goes to the shell's status
    /// bar.
    pub fn new(options: AppRootOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let AppRootOptions {
            app_home,
            tab_host,
            mut shells,
        } = options;
        let host = match tab_host {
            Some(factory) => factory(cx),
            None => Box::new(PlaceholderHost) as Box<dyn CenterTabHost>,
        };
        let engine = Engine::new(host);
        // A failure is the shell's to say: its own attach answers the same.
        if let Err(e) = engine.attach(&*window) {
            tracing::debug!("the web engine cannot attach to the window: {e}");
        }

        let mut store = WorkspacesStore::new(&app_home);
        let LoadedList { list, notice } = store.load();
        let workspace = list.at_launch();
        let open_id = workspace.id.clone();
        tracing::info!(workspace = %open_id, "opening the Workspace");
        let mut options = shells(&workspace_folder(&app_home, &open_id));
        options.workspace_name = Some(workspace.name.clone());
        let shell_host = engine.shell_host();
        options.tab_host = Some(Box::new(move |_: &mut App| {
            Box::new(shell_host) as Box<dyn CenterTabHost>
        }));
        let shell = cx.new(|cx| Shell::new(options, window, cx));
        if let Some(notice) = notice {
            let state = shell.read(cx).state().clone();
            state.update(cx, |state, cx| {
                state.set_lasting_status(StatusMessage::error(notice), cx)
            });
        }

        let subscriptions = vec![
            // The app quits (a signal, or the system's own Quit) with the
            // window still open.
            cx.on_app_quit(|this, cx| {
                this.shut_down(cx);
                async {}
            }),
            // Closing the window (and Quit, which closes it first) releases
            // the root before the app quits.
            cx.on_release(|this, cx| this.shut_down(cx)),
        ];
        Self {
            engine,
            shell,
            store,
            list,
            open_id,
            _subscriptions: subscriptions,
        }
    }

    /// The Workspace the shell is for.
    pub fn open_id(&self) -> &WorkspaceId {
        &self.open_id
    }

    /// The Workspaces this app knows.
    pub fn list(&self) -> &WorkspaceList {
        &self.list
    }

    pub fn shell(&self) -> &Entity<Shell> {
        &self.shell
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Shuts the shell down (its tabs close on the engine), then the engine;
    /// each happens once, whichever of quit and close comes first.
    fn shut_down(&mut self, cx: &mut App) {
        self.shell.update(cx, |shell, cx| shell.shut_down(cx));
        self.engine.shutdown();
    }
}

impl Render for AppRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.shell.clone())
    }
}
