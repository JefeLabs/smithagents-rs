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
//! While any overlay covers the window ([`Engine::occlude`] via
//! [`OcclusionGuard`], or [`Engine::set_hidden`]), the chat pages are hidden:
//! the engine holds the reference count, so overlapping overlays never
//! prematurely unhide the webview and no shell's rectangle reaches a page until
//! all overlays close. The theme and events still reach them.
//!
//! All [`CenterTabHost`] calls take the host out of its `RefCell` before
//! invoking it so any synchronous native delegate callback re-entering
//! [`Engine`] or [`ShellTabs`] never panics with `BorrowMutError` and drains
//! queued operations in FIFO order once the outer host call returns.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use raw_window_handle::HasWindowHandle;
use smithagents_center_host::{
    CenterTabHost, ExternalUrl, HostError, PageBoot, PixelRect, TabEvent, TabId, TabSpec,
};
use smithagents_theme::state::ThemeState;

/// What a tab opened after the engine shut down is told.
const SHUT_DOWN: &str = "the web engine has shut down";

/// What a reentrant `attach` or `open` call is told.
const REENTRANT_HOST: &str = "reentrant host call";

/// Where a hidden page is put before any rectangle is known: no size, at
/// the window's corner.
const NOWHERE: PixelRect = PixelRect {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
    scale: 1.0,
};

/// Which UI overlay layer is currently occluding the native center webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayLayer {
    WorkspacesPage,
    Annotator,
    Dialog,
    Popover,
    Menu,
}

/// RAII guard that keeps the center webview hidden while an overlay is active.
///
/// Acquiring a guard transitions visibility (`0 -> 1`); dropping the final
/// guard restores visibility/bounds (`1 -> 0`).
#[must_use]
pub struct OcclusionGuard {
    engine: Engine,
    layer: OverlayLayer,
}

impl Drop for OcclusionGuard {
    fn drop(&mut self) {
        let ops = {
            let mut meta = self.engine.inner.meta.borrow_mut();
            let was_hidden = meta.effective_hidden();
            meta.occlusion_count = meta.occlusion_count.saturating_sub(1);
            let count = meta.occlusion_count;
            let now_hidden = meta.effective_hidden();
            tracing::debug!(
                layer = ?self.layer,
                count,
                hidden = now_hidden,
                "releasing webview occlusion guard"
            );
            if was_hidden && !now_hidden && !meta.shut_down && meta.open_tabs > 0 {
                meta.unhide_ops()
            } else {
                Vec::new()
            }
        };
        for op in ops {
            self.engine.dispatch_op(op);
        }
    }
}

/// The window's one web engine, shared by the shells built on it.
///
/// Clones share the engine. Invariants: the host is attached at most once
/// and shut down at most once, and no call reaches it after its shutdown;
/// tab ids on the host come from one counter, from 1, and are never reused;
/// while hidden (via [`Engine::occlude`] or [`Engine::set_hidden`]), native-hide
/// hosts receive `set_hidden(true)` and fallback hosts receive 0×0 bounds;
/// no `RefCell` borrow is held across any [`CenterTabHost`] call.
#[derive(Clone)]
pub struct Engine {
    inner: Rc<EngineInner>,
}

struct EngineInner {
    meta: RefCell<EngineMeta>,
    host: RefCell<Option<Box<dyn CenterTabHost>>>,
}

struct EngineMeta {
    /// The first attach's result, which every later attach answers.
    attached: Option<Result<(), HostError>>,
    /// The id the host gives the next tab.
    next_id: u64,
    shut_down: bool,
    /// Manual hide flag (`Engine::set_hidden`), OR'd with `occlusion_count > 0`.
    hidden_manual: bool,
    /// Active `OcclusionGuard` count.
    occlusion_count: usize,
    /// The last rectangle a shell gave.
    bounds: Option<PixelRect>,
    /// How many tabs are open on the host, whichever shell opened them.
    open_tabs: usize,
    /// Whether the wrapped `CenterTabHost` supports `set_hidden` without 0×0 reflow.
    native_hide: bool,
    /// Void host calls queued when a synchronous host delegate re-enters `Engine`.
    pending: VecDeque<QueuedHostOp>,
}

#[derive(Clone)]
enum QueuedHostOp {
    Close(TabId),
    Show(TabId),
    SetHidden(bool),
    SetBounds(PixelRect),
    PushTheme(ThemeState),
    PushEvent { id: TabId, event: Box<TabEvent> },
    OpenExternal(ExternalUrl),
    Shutdown,
}

impl EngineMeta {
    fn effective_hidden(&self) -> bool {
        self.hidden_manual || self.occlusion_count > 0
    }

    /// What the pages are told under `0×0` fallback: while hidden, always a
    /// rectangle of no size (at the last rectangle's x, y and scale, else
    /// [`NOWHERE`]); while shown, the last rectangle a shell gave, if any.
    fn placed(&self) -> Option<PixelRect> {
        if !self.effective_hidden() {
            return self.bounds;
        }
        Some(self.bounds.map_or(NOWHERE, |rect| PixelRect {
            w: 0.0,
            h: 0.0,
            ..rect
        }))
    }

    fn hide_ops(&self) -> Vec<QueuedHostOp> {
        if self.native_hide {
            vec![QueuedHostOp::SetHidden(true)]
        } else {
            self.placed()
                .into_iter()
                .map(QueuedHostOp::SetBounds)
                .collect()
        }
    }

    fn unhide_ops(&self) -> Vec<QueuedHostOp> {
        if self.native_hide {
            let mut ops = Vec::with_capacity(2);
            if let Some(rect) = self.bounds {
                ops.push(QueuedHostOp::SetBounds(rect));
            }
            ops.push(QueuedHostOp::SetHidden(false));
            ops
        } else {
            self.placed()
                .into_iter()
                .map(QueuedHostOp::SetBounds)
                .collect()
        }
    }
}

/// Restores `host` into `EngineInner::host` even if a host call panics.
struct HostRestoreGuard<'a> {
    inner: &'a EngineInner,
    host: Option<Box<dyn CenterTabHost>>,
}

impl<'a> HostRestoreGuard<'a> {
    fn finish(mut self) {
        if let Some(mut host) = self.host.take() {
            drain_pending(self.inner, host.as_mut());
            *self.inner.host.borrow_mut() = Some(host);
        }
    }
}

impl Drop for HostRestoreGuard<'_> {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            *self.inner.host.borrow_mut() = Some(host);
        }
    }
}

fn execute_op(host: &mut dyn CenterTabHost, op: QueuedHostOp) -> bool {
    match op {
        QueuedHostOp::Close(id) => host.close(id),
        QueuedHostOp::Show(id) => host.show(id),
        QueuedHostOp::SetHidden(hidden) => host.set_hidden(hidden),
        QueuedHostOp::SetBounds(rect) => host.set_bounds(rect),
        QueuedHostOp::PushTheme(state) => host.push_theme(&state),
        QueuedHostOp::PushEvent { id, event } => host.push_event(id, &event),
        QueuedHostOp::OpenExternal(url) => host.open_external(&url),
        QueuedHostOp::Shutdown => {
            host.shutdown();
            return true;
        }
    }
    false
}

fn drain_pending(inner: &EngineInner, host: &mut dyn CenterTabHost) {
    loop {
        let next = inner.meta.borrow_mut().pending.pop_front();
        let Some(op) = next else {
            break;
        };
        if execute_op(host, op) {
            inner.meta.borrow_mut().pending.clear();
            break;
        }
    }
}

impl Engine {
    pub fn new(host: Box<dyn CenterTabHost>) -> Self {
        let native_hide = host.supports_native_hide();
        Self {
            inner: Rc::new(EngineInner {
                meta: RefCell::new(EngineMeta {
                    attached: None,
                    next_id: 1,
                    shut_down: false,
                    hidden_manual: false,
                    occlusion_count: 0,
                    bounds: None,
                    open_tabs: 0,
                    native_hide,
                    pending: VecDeque::new(),
                }),
                host: RefCell::new(Some(host)),
            }),
        }
    }

    /// Takes the host out, invokes `f` with zero borrows held, drains any
    /// operations queued reentrantly, and restores the host.
    fn try_with_host<R>(
        &self,
        f: impl FnOnce(&mut dyn CenterTabHost) -> R,
        on_reentrant: impl FnOnce() -> R,
    ) -> R {
        let taken = self.inner.host.borrow_mut().take();
        let Some(host) = taken else {
            return on_reentrant();
        };
        let mut guard = HostRestoreGuard {
            inner: &self.inner,
            host: Some(host),
        };
        let Some(host_ref) = guard.host.as_deref_mut() else {
            return on_reentrant();
        };
        let result = f(host_ref);
        guard.finish();
        result
    }

    /// Dispatches a void operation, queuing it in FIFO order if a host call is
    /// already in progress on the stack.
    fn dispatch_op(&self, op: QueuedHostOp) {
        let taken = self.inner.host.borrow_mut().take();
        let Some(host) = taken else {
            self.inner.meta.borrow_mut().pending.push_back(op);
            return;
        };
        let mut guard = HostRestoreGuard {
            inner: &self.inner,
            host: Some(host),
        };
        if let Some(host_ref) = guard.host.as_deref_mut() {
            if execute_op(host_ref, op) {
                self.inner.meta.borrow_mut().pending.clear();
            }
        }
        guard.finish();
    }

    /// Attaches the host once; every later call answers a copy of the first
    /// result (the same variant; `HostError::Serialize` becomes
    /// `HostError::Engine` with its text). An engine shut down before it
    /// was ever attached answers that it has shut down.
    pub fn attach(&self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        {
            let meta = self.inner.meta.borrow();
            if let Some(first) = &meta.attached {
                return copy_result(first);
            }
            if meta.shut_down {
                return Err(HostError::Engine(SHUT_DOWN.into()));
            }
        }
        tracing::debug!("attaching the web engine to the window");
        let result = self.try_with_host(
            |host| host.attach(window),
            || Err(HostError::Engine(REENTRANT_HOST.into())),
        );
        self.inner.meta.borrow_mut().attached = Some(copy_result(&result));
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
        {
            let mut meta = self.inner.meta.borrow_mut();
            if std::mem::replace(&mut meta.shut_down, true) {
                return;
            }
        }
        tracing::debug!("shutting the web engine down");
        self.dispatch_op(QueuedHostOp::Shutdown);
    }

    pub fn is_shut_down(&self) -> bool {
        self.inner.meta.borrow().shut_down
    }

    /// Acquires a reference-counted occlusion guard for `layer`.
    ///
    /// Transitions visibility (`0 -> 1`) on first acquisition and restores
    /// visibility/bounds only when the final guard drops (`1 -> 0`).
    pub fn occlude(&self, layer: OverlayLayer) -> OcclusionGuard {
        let ops = {
            let mut meta = self.inner.meta.borrow_mut();
            let was_hidden = meta.effective_hidden();
            meta.occlusion_count += 1;
            let count = meta.occlusion_count;
            tracing::debug!(?layer, count, "acquiring webview occlusion guard");
            if !was_hidden && !meta.shut_down && meta.open_tabs > 0 {
                meta.hide_ops()
            } else {
                Vec::new()
            }
        };
        for op in ops {
            self.dispatch_op(op);
        }
        OcclusionGuard {
            engine: self.clone(),
            layer,
        }
    }

    /// Sets the manual hidden flag (for tests or direct callers; overlay code
    /// should prefer [`Engine::occlude`]).
    ///
    /// Hidden: native-hide hosts receive `set_hidden(true)`, and fallback
    /// hosts receive bounds of size zero (the last rectangle's x, y and scale).
    /// Shown again (when no [`OcclusionGuard`] remains active): the host is
    /// unhidden and given the last rectangle a shell gave.
    pub fn set_hidden(&self, hidden: bool) {
        let ops = {
            let mut meta = self.inner.meta.borrow_mut();
            let was_hidden = meta.effective_hidden();
            if std::mem::replace(&mut meta.hidden_manual, hidden) == hidden {
                return;
            }
            let now_hidden = meta.effective_hidden();
            tracing::debug!(
                hidden = now_hidden,
                manual = hidden,
                occlusions = meta.occlusion_count,
                "the chat pages are hidden or shown"
            );
            if was_hidden == now_hidden || meta.shut_down || meta.open_tabs == 0 {
                return;
            }
            if now_hidden {
                meta.hide_ops()
            } else {
                meta.unhide_ops()
            }
        };
        for op in ops {
            self.dispatch_op(op);
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.inner.meta.borrow().effective_hidden()
    }

    pub fn occlusion_count(&self) -> usize {
        self.inner.meta.borrow().occlusion_count
    }

    /// Dispatches `op` on the host unless the engine has shut down.
    fn with_host(&self, op: QueuedHostOp) {
        if self.inner.meta.borrow().shut_down {
            return;
        }
        self.dispatch_op(op);
    }
}

/// One shell's host on the engine. `attach` is [`Engine::attach`]. `open`
/// gives the tab the engine's next id (from 1, never reused, also when the
/// host refuses it) and keeps the shell's id -> engine id; while the pages
/// are hidden, a page it opens is hidden from the start. `close` and `show`
/// translate (an unknown id: nothing). `set_bounds` is remembered as the
/// engine's last rectangle and passes through unless the pages are hidden;
/// `push_theme`, `push_event`, and `open_external` pass through. `shutdown`
/// closes on the host every tab of this shell still open, oldest first, and
/// never shuts the host down. Once the engine is shut down nothing reaches
/// the host, and `open` answers `HostError::Engine("the web engine has shut down".into())`.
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
        let (id, shells) = {
            let mut meta = self.engine.inner.meta.borrow_mut();
            if meta.shut_down {
                return Err(HostError::Engine(SHUT_DOWN.into()));
            }
            let id = TabId(meta.next_id);
            meta.next_id += 1;
            (id, spec.id)
        };
        tracing::debug!(
            tab = shells.0,
            engine_tab = id.0,
            "opening a tab on the engine"
        );
        self.engine.try_with_host(
            |host| host.open(TabSpec { id, ..spec }, boot),
            || Err(HostError::Engine(REENTRANT_HOST.into())),
        )?;
        let ops = {
            let mut meta = self.engine.inner.meta.borrow_mut();
            meta.open_tabs += 1;
            if meta.effective_hidden() && !meta.shut_down {
                meta.hide_ops()
            } else {
                Vec::new()
            }
        };
        for op in ops {
            self.engine.dispatch_op(op);
        }
        self.open.push((shells, id));
        Ok(())
    }

    fn close(&mut self, id: TabId) {
        let Some(at) = self.open.iter().position(|(shell, _)| *shell == id) else {
            return;
        };
        let (_, engine_id) = self.open.remove(at);
        self.engine.inner.meta.borrow_mut().open_tabs -= 1;
        self.engine.with_host(QueuedHostOp::Close(engine_id));
    }

    fn show(&mut self, id: TabId) {
        if let Some(engine_id) = self.engine_id(id) {
            self.engine.with_host(QueuedHostOp::Show(engine_id));
        }
    }

    fn set_bounds(&mut self, rect: PixelRect) {
        let send = {
            let mut meta = self.engine.inner.meta.borrow_mut();
            meta.bounds = Some(rect);
            !meta.effective_hidden() && !meta.shut_down
        };
        if send {
            self.engine.dispatch_op(QueuedHostOp::SetBounds(rect));
        }
    }

    fn push_theme(&mut self, state: &ThemeState) {
        self.engine
            .with_host(QueuedHostOp::PushTheme(state.clone()));
    }

    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        if let Some(engine_id) = self.engine_id(id) {
            self.engine.with_host(QueuedHostOp::PushEvent {
                id: engine_id,
                event: Box::new(event.clone()),
            });
        }
    }

    fn open_external(&mut self, url: &ExternalUrl) {
        self.engine
            .with_host(QueuedHostOp::OpenExternal(url.clone()));
    }

    fn shutdown(&mut self) {
        let open = std::mem::take(&mut self.open);
        tracing::debug!(tabs = open.len(), "closing a shell's tabs on the engine");
        self.engine.inner.meta.borrow_mut().open_tabs -= open.len();
        for (_, engine_id) in open {
            self.engine.with_host(QueuedHostOp::Close(engine_id));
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
