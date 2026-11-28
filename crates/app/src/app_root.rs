//! The main window's root view, [`AppRoot`], above the shell.
//!
//! It owns the window's one web engine ([`Engine`]): it builds the engine
//! once, as the root is built, attaches it to the window once and shuts it
//! down once, when the window closes or the app quits, after the shell. The engine therefore
//! outlives the shell, which reaches it through its own
//! [`ShellTabs`](crate::engine::ShellTabs) and closes only its own tabs when
//! it shuts down.
//!
//! The root builds the one [`Shell`] for the app home from its
//! [`ShellFactory`] and draws it at full size.

use std::path::{Path, PathBuf};

use gpui_kit::{
    div, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window,
};
use smithagents_center_host::CenterTabHost;

use crate::engine::Engine;
use crate::shell::{Shell, ShellOptions, TabHostFactory};
use crate::tabs::PlaceholderHost;

/// Builds the options of the shell for the Workspace whose folder on this
/// computer is given (its daemon home and the folder of its app files).
pub type ShellFactory = Box<dyn FnMut(&Path) -> ShellOptions>;

/// How to build an [`AppRoot`].
pub struct AppRootOptions {
    /// Where the app keeps its files; the shell's folder.
    pub app_home: PathBuf,
    /// Builds the engine, once, as the root is built; `None` is
    /// [`PlaceholderHost`].
    pub tab_host: Option<TabHostFactory>,
    /// Builds the shell's options; the root puts the shell on its engine
    /// (it replaces their `tab_host`).
    pub shells: ShellFactory,
}

/// The main window's root view: the engine, and the one shell.
pub struct AppRoot {
    engine: Engine,
    shell: Entity<Shell>,
    _subscriptions: Vec<Subscription>,
}

impl AppRoot {
    /// Builds the engine from `options.tab_host` and attaches it to `window`,
    /// then the shell from `options.shells` for the app home, on the engine.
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

        let mut options = shells(&app_home);
        let shell_host = engine.shell_host();
        options.tab_host = Some(Box::new(move |_: &mut App| {
            Box::new(shell_host) as Box<dyn CenterTabHost>
        }));
        let shell = cx.new(|cx| Shell::new(options, window, cx));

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
            _subscriptions: subscriptions,
        }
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
