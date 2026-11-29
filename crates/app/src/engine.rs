//! The window's one web engine, shared by the shells built on it. GPUI-free,
//! like [`crate::tabs`], so it is tested against a
//! [`RecordingHost`](smithagents_center_host::RecordingHost).
//!
//! The [`AppRoot`](crate::app_root::AppRoot) builds the [`Engine`] once,
//! attaches it to the window once and shuts it down once, when the window
//! closes or the app quits. A shell reaches it through its own
//! [`ShellTabs`], which the shell's [`TabManager`](crate::tabs::TabManager)
//! takes as its host. The shell keeps numbering its tabs as it always has;
//! the adapter gives each tab the engine's next id, from one counter, so no
//! id is used twice on the engine whichever shell opened it. A shell's own
//! shutdown closes only its tabs: the engine stays up for the next shell.
//!
//! While the start page shows, the chat pages are hidden
//! ([`Engine::set_hidden`]): the engine, not a shell, holds that, so no
//! shell's rectangle reaches a page until they are shown again. The theme
//! still reaches them.

use std::cell::RefCell;
use std::rc::Rc;

use raw_window_handle::HasWindowHandle;
use smithagents_center_host::{
    CenterTabHost, ExternalUrl, HostError, PageBoot, PixelRect, TabId, TabSpec,
};
use smithagents_theme::state::ThemeState;

/// What a tab opened after the engine shut down is told.
const SHUT_DOWN: &str = "the web engine has shut down";

/// Where a hidden page is put before any rectangle is known: no size, at
/// the window's corner.
const NOWHERE: PixelRect = PixelRect {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
    scale: 1.0,
};

/// The window's one web engine, shared by the shells built on it.
///
/// Clones share the engine. Invariants: the host is attached at most once
/// and shut down at most once, and no call reaches it after its shutdown;
/// tab ids on the host come from one counter, from 1, and are never reused;
/// while hidden, every rectangle the host is told has no size.
#[derive(Clone)]
pub struct Engine {
    inner: Rc<RefCell<EngineState>>,
}

struct EngineState {
    host: Box<dyn CenterTabHost>,
    /// The first attach's result, which every later attach answers.
    attached: Option<Result<(), HostError>>,
    /// The id the host gives the next tab.
    next_id: u64,
    shut_down: bool,
    /// The chat pages are hidden: they have bounds of size zero.
    hidden: bool,
    /// The last rectangle a shell gave.
    bounds: Option<PixelRect>,
    /// How many tabs are open on the host, whichever shell opened them.
    open_tabs: usize,
}

impl EngineState {
    /// What the pages are told: while hidden, always a rectangle of no size
    /// (at the last rectangle's x, y and scale, else [`NOWHERE`]); while
    /// shown, the last rectangle a shell gave, if any.
    fn placed(&self) -> Option<PixelRect> {
        if !self.hidden {
            return self.bounds;
        }
        Some(self.bounds.map_or(NOWHERE, |rect| PixelRect {
            w: 0.0,
            h: 0.0,
            ..rect
        }))
    }
}

impl Engine {
    pub fn new(host: Box<dyn CenterTabHost>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(EngineState {
                host,
                attached: None,
                next_id: 1,
                shut_down: false,
                hidden: false,
                bounds: None,
                open_tabs: 0,
            })),
        }
    }

    /// Attaches the host once; every later call answers a copy of the first
    /// result (the same variant; `HostError::Serialize` becomes
    /// `HostError::Engine` with its text). An engine shut down before it
    /// was ever attached answers that it has shut down.
    pub fn attach(&self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        let mut engine = self.inner.borrow_mut();
        if let Some(first) = &engine.attached {
            return copy_result(first);
        }
        if engine.shut_down {
            return Err(HostError::Engine(SHUT_DOWN.into()));
        }
        tracing::debug!("attaching the web engine to the window");
        let result = engine.host.attach(window);
        engine.attached = Some(copy_result(&result));
        result
    }

    /// A new shell's host on this engine, with no tab open yet.
    pub fn shell_host(&self) -> ShellTabs {
        ShellTabs {
            engine: self.clone(),
            open: Vec::new(),
        }
    }

    /// Shuts the host down, once; no call reaches it afterwards.
    pub fn shutdown(&self) {
        let mut engine = self.inner.borrow_mut();
        if std::mem::replace(&mut engine.shut_down, true) {
            return;
        }
        tracing::debug!("shutting the web engine down");
        engine.host.shutdown();
    }

    pub fn is_shut_down(&self) -> bool {
        self.inner.borrow().shut_down
    }

    /// Hidden: every chat page gets bounds of size zero (the last rectangle's x, y and scale)
    /// and a shell's `set_bounds` is only remembered. Shown again: the last rectangle a shell
    /// gave. Bounds reach the host only while a tab is open on it, and, to show the pages,
    /// a rectangle is known.
    ///
    /// Hiding needs no rectangle: before one is known the pages get
    /// bounds of size zero at the window's corner. A page opened while
    /// hidden gets bounds of size zero too. The theme reaches the pages
    /// either way.
    pub fn set_hidden(&self, hidden: bool) {
        let mut engine = self.inner.borrow_mut();
        if std::mem::replace(&mut engine.hidden, hidden) == hidden {
            return;
        }
        tracing::debug!(hidden, "the chat pages are hidden or shown");
        if engine.shut_down || engine.open_tabs == 0 {
            return;
        }
        if let Some(rect) = engine.placed() {
            engine.host.set_bounds(rect);
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.inner.borrow().hidden
    }

    /// Makes `call` on the host, unless the engine has shut down.
    fn with_host(&self, call: impl FnOnce(&mut dyn CenterTabHost)) {
        let mut engine = self.inner.borrow_mut();
        if !engine.shut_down {
            call(engine.host.as_mut());
        }
    }
}

/// One shell's host on the engine. `attach` is [`Engine::attach`]. `open`
/// gives the tab the engine's next id (from 1, never reused, also when the
/// host refuses it) and keeps the shell's id -> engine id; while the pages
/// are hidden, a page it opens gets bounds of size zero. `close` and `show`
/// translate (an unknown id: nothing). `set_bounds` is remembered as the
/// engine's last rectangle and passes through unless the pages are hidden
/// ([`Engine::set_hidden`]); `push_theme` and `open_external` pass through.
/// `shutdown` closes on the host every tab of this shell still open, oldest
/// first, and never shuts the host down. Once
/// the engine is shut down nothing reaches the host, and `open` answers
/// `HostError::Engine("the web engine has shut down".into())`.
pub struct ShellTabs {
    engine: Engine,
    /// This shell's tabs open on the engine, oldest first: (the shell's id,
    /// the engine's id).
    open: Vec<(TabId, TabId)>,
}

impl ShellTabs {
    fn engine_id(&self, id: TabId) -> Option<TabId> {
        self.open
            .iter()
            .find(|(shell, _)| *shell == id)
            .map(|(_, engine)| *engine)
    }
}

impl CenterTabHost for ShellTabs {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.engine.attach(window)
    }

    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        let mut engine = self.engine.inner.borrow_mut();
        if engine.shut_down {
            return Err(HostError::Engine(SHUT_DOWN.into()));
        }
        let id = TabId(engine.next_id);
        engine.next_id += 1;
        let shells = spec.id;
        tracing::debug!(
            tab = shells.0,
            engine_tab = id.0,
            "opening a tab on the engine"
        );
        engine.host.open(TabSpec { id, ..spec }, boot)?;
        engine.open_tabs += 1;
        if engine.hidden {
            // The shell's own rectangle follows the open, and is only
            // remembered: the page is hidden from the start.
            if let Some(rect) = engine.placed() {
                engine.host.set_bounds(rect);
            }
        }
        self.open.push((shells, id));
        Ok(())
    }

    fn close(&mut self, id: TabId) {
        let Some(at) = self.open.iter().position(|(shell, _)| *shell == id) else {
            return;
        };
        let (_, engine_id) = self.open.remove(at);
        self.engine.inner.borrow_mut().open_tabs -= 1;
        self.engine.with_host(|host| host.close(engine_id));
    }

    fn show(&mut self, id: TabId) {
        if let Some(engine_id) = self.engine_id(id) {
            self.engine.with_host(|host| host.show(engine_id));
        }
    }

    fn set_bounds(&mut self, rect: PixelRect) {
        let mut engine = self.engine.inner.borrow_mut();
        engine.bounds = Some(rect);
        if !engine.hidden && !engine.shut_down {
            engine.host.set_bounds(rect);
        }
    }

    fn push_theme(&mut self, state: &ThemeState) {
        self.engine.with_host(|host| host.push_theme(state));
    }

    fn open_external(&mut self, url: &ExternalUrl) {
        self.engine.with_host(|host| host.open_external(url));
    }

    fn shutdown(&mut self) {
        let open = std::mem::take(&mut self.open);
        tracing::debug!(tabs = open.len(), "closing a shell's tabs on the engine");
        self.engine.inner.borrow_mut().open_tabs -= open.len();
        for (_, engine_id) in open {
            self.engine.with_host(|host| host.close(engine_id));
        }
    }
}

/// A copy of an attach result, for a later attach.
fn copy_result(result: &Result<(), HostError>) -> Result<(), HostError> {
    match result {
        Ok(()) => Ok(()),
        Err(error) => Err(copy_error(error)),
    }
}

/// The same error again; a serialization error, which cannot be copied,
/// becomes an engine error with its text.
fn copy_error(error: &HostError) -> HostError {
    match error {
        HostError::InvalidPort => HostError::InvalidPort,
        HostError::Serialize(_) => HostError::Engine(error.to_string()),
        HostError::InvalidOrigin => HostError::InvalidOrigin,
        HostError::EmptyBootValue => HostError::EmptyBootValue,
        HostError::Engine(text) => HostError::Engine(text.clone()),
    }
}
