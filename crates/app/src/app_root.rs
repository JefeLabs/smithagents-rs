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
//!
//! Opening another Workspace ([`AppRoot::open_workspace`]) records it in the
//! list, shuts the shell down and builds the next one, from the same factory
//! and on the same engine. Only the store that loaded the list saves it; a
//! list that could not be read or set aside is never saved, and every shell
//! says so.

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
    workspace_folder, LoadedList, Workspace, WorkspaceId, WorkspaceList, WorkspacesStore,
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
    app_home: PathBuf,
    shells: ShellFactory,
    shell: Entity<Shell>,
    /// The one writer of the list's file: only the store that loaded the
    /// list may save it.
    store: WorkspacesStore,
    list: WorkspaceList,
    /// The notice of a list that could not be read or set aside (the store
    /// refuses to save it), which every shell says.
    held_notice: Option<String>,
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
        let held_notice = notice.clone().filter(|_| store.is_held());
        let workspace = list.at_launch().clone();
        tracing::info!(workspace = %workspace.id, "opening the Workspace");
        let shell = build_shell(&mut shells, &engine, &app_home, &workspace, window, cx);
        if let Some(notice) = notice {
            say_lasting(&shell, notice, cx);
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
            app_home,
            shells,
            shell,
            store,
            list,
            held_notice,
            open_id: workspace.id,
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

    /// Opens Workspace `id`. Not a Workspace this version opens: nothing (a debug log).
    /// The open one: nothing is rebuilt. Another: records it as last_opened and saves the
    /// list (a failure is an Error status in the new shell: "Could not save the list of
    /// Workspaces: <error>"), shuts the current shell down (`Shell::shut_down`) and drops it,
    /// then builds the new one from the factory with its folder and name (a shell takes the
    /// focus as it is built).
    ///
    /// A list that could not be read or set aside is not saved: the new
    /// shell says its notice instead, once. Both texts are lasting statuses,
    /// which the connection coming up does not clear.
    ///
    /// The old shell's shutdown saves its layout, so the new shell reads it,
    /// closes its tabs on the engine and stops its daemon link, waiting for
    /// the link's thread, which ends at its next await: what the switch
    /// waits on is local files and, at most, a daemon being spawned, never
    /// the network. Nothing keeps the old shell alive once it is replaced.
    pub fn open_workspace(
        &mut self,
        id: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.list.workspace(id).cloned() else {
            tracing::debug!(workspace = %id, "not a Workspace this version opens");
            return;
        };
        if workspace.id == self.open_id {
            tracing::debug!(workspace = %id, "the Workspace is already open");
            return;
        }
        tracing::info!(workspace = %id, "opening the Workspace");
        self.list.set_last_opened(id);
        let status = match &self.held_notice {
            Some(notice) => Some(notice.clone()),
            None => self.store.save(&self.list).err().map(|e| {
                tracing::warn!(
                    "cannot save the list of Workspaces to {}: {e}",
                    self.store.path().display()
                );
                format!("Could not save the list of Workspaces: {e}")
            }),
        };

        self.shell.update(cx, |shell, cx| shell.shut_down(cx));
        // Replacing the shell drops the root's handle, the only one: the old
        // shell is released when this update ends.
        self.shell = build_shell(
            &mut self.shells,
            &self.engine,
            &self.app_home,
            &workspace,
            window,
            cx,
        );
        self.open_id = workspace.id;
        if let Some(text) = status {
            say_lasting(&self.shell, text, cx);
        }
        cx.notify();
    }

    /// Shuts the shell down (its tabs close on the engine), then the engine;
    /// each happens once, whichever of quit and close comes first.
    fn shut_down(&mut self, cx: &mut App) {
        self.shell.update(cx, |shell, cx| shell.shut_down(cx));
        self.engine.shutdown();
    }
}

/// The shell of `workspace`: its options from `shells` for its folder, on
/// its own host on `engine`, with its name. It takes the focus.
fn build_shell(
    shells: &mut ShellFactory,
    engine: &Engine,
    app_home: &Path,
    workspace: &Workspace,
    window: &mut Window,
    cx: &mut Context<AppRoot>,
) -> Entity<Shell> {
    let mut options = shells(&workspace_folder(app_home, &workspace.id));
    options.workspace_name = Some(workspace.name.clone());
    let shell_host = engine.shell_host();
    options.tab_host = Some(Box::new(move |_: &mut App| {
        Box::new(shell_host) as Box<dyn CenterTabHost>
    }));
    cx.new(|cx| Shell::new(options, window, cx))
}

/// Says `text` in `shell`'s status bar as an error the connection coming up
/// does not clear: it is about the app.
fn say_lasting(shell: &Entity<Shell>, text: String, cx: &mut App) {
    let state = shell.read(cx).state().clone();
    state.update(cx, |state, cx| {
        state.set_lasting_status(StatusMessage::error(text), cx)
    });
}

impl Render for AppRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.shell.clone())
    }
}
