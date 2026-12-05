//! The window's one web engine ([`Engine`]) and each shell's host on it
//! ([`ShellTabs`]), against a [`RecordingHost`]: one attach whatever the
//! number of shells, tab ids from one counter, a shell's shutdown closing
//! only its own tabs, nothing reaching the host after the engine shuts
//! down, and the chat pages hidden under the start page and shown again at
//! the last rectangle. No GPUI.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::root::NoWindowHost;
use common::ui::{agent, theme_state};
use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use smithagents_app::engine::{Engine, OverlayLayer, ShellTabs};
use smithagents_app::model::Effect;
use smithagents_app::tabs::{SharedHost, TabManager};
use smithagents_center_host::{
    page_boot, CenterTabHost, ExternalUrl, HostCall, HostError, PageBoot, PixelRect, RecordingHost,
    TabEvent, TabId, TabKind, TabSpec,
};
use smithagents_core::agent::Agent;
use smithagents_core::daemon::DaemonToken;
use smithagents_theme::state::ThemeState;
use smithagents_theme::tokens::Appearance;

const PORT: u16 = 4123;
const TOKEN: &str = "tok-SECRET-first-4123";
const ORIGIN: &str = "smithagents://app";

/// [`TOKEN`] as the manager takes it.
static FIRST: std::sync::LazyLock<DaemonToken> = std::sync::LazyLock::new(|| TOKEN.into());

fn conn() -> Option<(u16, &'static DaemonToken)> {
    Some((PORT, &*FIRST))
}

struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

/// An engine over a recording host, and a handle on that host.
fn engine() -> (Engine, Rc<RefCell<RecordingHost>>) {
    let host = SharedHost::new(RecordingHost::default());
    let handle = host.handle();
    (Engine::new(Box::new(host)), handle)
}

/// A shell's tab manager on `host`, as the shell builds it.
fn manager(host: ShellTabs) -> TabManager<ShellTabs> {
    TabManager::new(host, ORIGIN.into(), theme_state(Appearance::Dark))
}

fn open(m: &mut TabManager<ShellTabs>, agent: &Agent) {
    m.handle(Effect::OpenCenterTab(agent.id), Some(agent), conn())
        .expect("the tab opens");
}

fn rect(w: f64) -> PixelRect {
    PixelRect {
        x: 10.0,
        y: 20.0,
        w,
        h: 300.0,
        scale: 2.0,
    }
}

fn without_bounds(calls: Vec<HostCall>) -> Vec<HostCall> {
    calls
        .into_iter()
        .filter(|call| !matches!(call, HostCall::SetBounds(_)))
        .collect()
}

/// Each call in a few words: `open 1 Mercury`, `show 1`, `close 1`.
fn kinds(calls: Vec<HostCall>) -> Vec<String> {
    calls
        .iter()
        .map(|call| match call {
            HostCall::Attach => "attach".to_owned(),
            HostCall::Open { spec, .. } => format!("open {} {}", spec.id.0, spec.title),
            HostCall::Close(id) => format!("close {}", id.0),
            HostCall::Show(id) => format!("show {}", id.0),
            HostCall::SetHidden(hidden) => format!("hidden {hidden}"),
            HostCall::SetBounds(_) => "bounds".to_owned(),
            HostCall::PushTheme(_) => "theme".to_owned(),
            HostCall::PushEvent { id, .. } => format!("event {}", id.0),
            HostCall::OpenExternal(url) => format!("external {}", url.as_str()),
            HostCall::Shutdown => "shutdown".to_owned(),
        })
        .collect()
}

fn count(host: &Rc<RefCell<RecordingHost>>, call: HostCall) -> usize {
    host.borrow()
        .calls()
        .iter()
        .filter(|made| **made == call)
        .count()
}

#[test]
fn the_engine_attaches_once_and_every_shell_hears_the_same_answer() {
    let (engine, host) = engine();
    engine.attach(&NoWindow).unwrap();
    engine.shell_host().attach(&NoWindow).unwrap();
    engine.shell_host().attach(&NoWindow).unwrap();
    assert_eq!(host.borrow().calls(), [HostCall::Attach]);

    let windowless = SharedHost::new(NoWindowHost::default());
    let windowless_handle = windowless.handle();
    let failing = Engine::new(Box::new(windowless));
    for _ in 0..2 {
        let err = failing.shell_host().attach(&NoWindow).unwrap_err();
        assert_eq!(err.to_string(), "web engine error: no window");
    }
    assert_eq!(
        windowless_handle.borrow().0.calls(),
        [HostCall::Attach],
        "the failed attach is not tried again"
    );
}

#[test]
fn shells_on_one_engine_never_share_a_tab_id() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (engine, host) = engine();
    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);
    a.shutdown();
    let mut b = manager(engine.shell_host());
    open(&mut b, &venus);

    assert_eq!(host.borrow().opened_ids(), vec![TabId(1), TabId(2)]);
    assert_eq!(
        b.tab_id(venus.id),
        Some(TabId(1)),
        "a shell keeps its own numbering"
    );
    let calls = host.borrow().calls().to_vec();
    assert_eq!(
        kinds(without_bounds(calls.clone())),
        [
            "open 1 Mercury",
            "show 1",
            "close 1",
            "open 2 Venus",
            "show 2"
        ]
    );
    // The spec the host got is the shell's but for its id; the boot is the
    // shell's, unchanged.
    let shells_spec = TabSpec {
        id: TabId(1),
        kind: TabKind::Chat {
            agent_id: venus.id.to_string(),
        },
        title: "Venus".into(),
    };
    let shells_boot = page_boot(
        &shells_spec,
        PORT,
        TOKEN,
        &theme_state(Appearance::Dark),
        ORIGIN,
    )
    .unwrap();
    let venus_open = calls
        .iter()
        .find(|call| matches!(call, HostCall::Open { spec, .. } if spec.title == "Venus"))
        .expect("Venus was opened");
    assert_eq!(
        venus_open,
        &HostCall::Open {
            spec: TabSpec {
                id: TabId(2),
                ..shells_spec
            },
            boot: shells_boot,
        }
    );
}

#[test]
fn a_shells_shutdown_closes_its_own_tabs_and_never_the_engine() {
    let [mercury, earth, venus] = ["Mercury", "Earth", "Venus"].map(agent);
    let (engine, host) = engine();
    let mut a = manager(engine.shell_host());
    let mut b = manager(engine.shell_host());
    open(&mut a, &mercury);
    open(&mut a, &earth);
    open(&mut b, &venus);
    assert_eq!(host.borrow().opened_ids(), [TabId(1), TabId(2), TabId(3)]);
    let before = host.borrow().calls().len();

    a.shutdown();
    assert_eq!(
        host.borrow().calls()[before..],
        [HostCall::Close(TabId(1)), HostCall::Close(TabId(2))],
        "oldest first"
    );

    b.handle(Effect::FocusCenterTab(venus.id), None, None)
        .unwrap();
    assert_eq!(
        host.borrow().calls().last(),
        Some(&HostCall::Show(TabId(3)))
    );
    assert!(!host.borrow().calls().contains(&HostCall::Shutdown));
    assert!(!engine.is_shut_down());
}

#[test]
fn the_engine_shuts_down_once_and_nothing_reaches_it_after() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (engine, host) = engine();
    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);

    engine.shutdown();
    engine.shutdown();
    assert!(engine.is_shut_down());
    assert_eq!(count(&host, HostCall::Shutdown), 1);
    assert_eq!(host.borrow().calls().last(), Some(&HostCall::Shutdown));

    let before = host.borrow().calls().len();
    a.on_bounds(rect(500.0));
    a.set_theme(theme_state(Appearance::Light));
    a.handle(Effect::CloseCenterTab(mercury.id), None, None)
        .unwrap();
    let err = a
        .handle(Effect::OpenCenterTab(venus.id), Some(&venus), conn())
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "web engine error: the web engine has shut down"
    );
    a.shutdown();
    // The engine never attached: a late attach does not reach it either.
    let _ = engine.shell_host().attach(&NoWindow);
    assert_eq!(
        host.borrow().calls().len(),
        before,
        "no call after the shutdown"
    );
}

/// `rect` with no size: where a hidden page sits.
fn hidden(rect: PixelRect) -> PixelRect {
    PixelRect {
        w: 0.0,
        h: 0.0,
        ..rect
    }
}

#[test]
fn hidden_pages_have_no_size_until_shown_again() {
    let mercury = agent("Mercury");
    let (engine, host) = engine();
    engine.attach(&NoWindow).unwrap();
    let calls_after_attach = || host.borrow().calls()[1..].to_vec();
    let last = || host.borrow().calls().last().cloned().expect("a call");

    engine.set_hidden(true);
    assert!(engine.is_hidden());
    engine.set_hidden(false);
    assert!(!engine.is_hidden());
    assert!(calls_after_attach().is_empty(), "no tab open: no bounds");

    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);
    a.on_bounds(rect(500.0));
    engine.set_hidden(true);
    assert_eq!(last(), HostCall::SetBounds(hidden(rect(500.0))));
    a.on_bounds(rect(600.0));
    assert_eq!(
        last(),
        HostCall::SetBounds(hidden(rect(500.0))),
        "only remembered"
    );
    let before = host.borrow().calls().len();
    engine.set_hidden(true);
    assert_eq!(host.borrow().calls().len(), before, "hidden once");

    engine.set_hidden(false);
    assert_eq!(last(), HostCall::SetBounds(rect(600.0)));
}

#[test]
fn hidden_pages_still_hear_the_theme_and_a_page_opened_under_them_has_no_size() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (engine, host) = engine();
    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);
    a.on_bounds(rect(500.0));
    engine.set_hidden(true);

    a.set_theme(theme_state(Appearance::Light));
    assert_eq!(
        host.borrow().calls().last(),
        Some(&HostCall::PushTheme(theme_state(Appearance::Light)))
    );

    // The first shell goes and the next opens a page while they are hidden:
    // it has no size either, and the next shell's rectangle is remembered.
    a.shutdown();
    let mut b = manager(engine.shell_host());
    b.on_bounds(rect(700.0));
    let before = host.borrow().calls().len();
    open(&mut b, &venus);
    let opened = host.borrow().calls()[before..].to_vec();
    assert_eq!(kinds(opened.clone()), ["open 2 Venus", "bounds", "show 2"]);
    assert_eq!(opened[1], HostCall::SetBounds(hidden(rect(500.0))));

    engine.set_hidden(false);
    assert_eq!(
        host.borrow().calls().last(),
        Some(&HostCall::SetBounds(rect(700.0)))
    );
}

#[test]
fn a_page_is_hidden_even_before_a_rectangle_is_known() {
    // No rectangle yet: the hidden page has no size, at the window's corner.
    let nowhere = PixelRect {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
        scale: 1.0,
    };
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));

    // Opened while hidden.
    let (first, host) = engine();
    first.set_hidden(true);
    let mut a = manager(first.shell_host());
    open(&mut a, &mercury);
    let calls = host.borrow().calls().to_vec();
    assert_eq!(kinds(calls.clone()), ["open 1 Mercury", "bounds", "show 1"]);
    assert_eq!(calls[1], HostCall::SetBounds(nowhere));
    a.on_bounds(rect(500.0));
    assert_eq!(host.borrow().calls().len(), calls.len(), "only remembered");
    first.set_hidden(false);
    assert_eq!(
        host.borrow().calls().last(),
        Some(&HostCall::SetBounds(rect(500.0)))
    );

    // Opened, then hidden.
    let (other, other_host) = engine();
    let mut b = manager(other.shell_host());
    open(&mut b, &venus);
    other.set_hidden(true);
    assert_eq!(
        other_host.borrow().calls().last(),
        Some(&HostCall::SetBounds(nowhere))
    );
}

/// Records every call; refuses the page of an agent named Mercury.
#[derive(Default)]
struct PickyHost(RecordingHost);

impl CenterTabHost for PickyHost {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.0.attach(window)
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        if spec.title == "Mercury" {
            return Err(HostError::Engine("refused".into()));
        }
        self.0.open(spec, boot)
    }
    fn close(&mut self, id: TabId) {
        self.0.close(id)
    }
    fn show(&mut self, id: TabId) {
        self.0.show(id)
    }
    fn set_hidden(&mut self, hidden: bool) {
        self.0.set_hidden(hidden)
    }
    fn supports_native_hide(&self) -> bool {
        self.0.supports_native_hide()
    }
    fn set_bounds(&mut self, rect: PixelRect) {
        self.0.set_bounds(rect)
    }
    fn push_theme(&mut self, state: &ThemeState) {
        self.0.push_theme(state)
    }
    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        self.0.push_event(id, event)
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        self.0.open_external(url)
    }
    fn shutdown(&mut self) {
        self.0.shutdown()
    }
}

#[test]
fn a_refused_tab_uses_up_its_id_and_an_id_a_shell_never_opened_reaches_nothing() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let picky = SharedHost::new(PickyHost::default());
    let host = picky.handle();
    let engine = Engine::new(Box::new(picky));
    let mut a = manager(engine.shell_host());
    let mut b = manager(engine.shell_host());

    assert!(a
        .handle(Effect::OpenCenterTab(mercury.id), Some(&mercury), conn())
        .is_err());
    open(&mut b, &venus);
    assert_eq!(
        host.borrow().0.opened_ids(),
        [TabId(2)],
        "the refused tab's id is never handed out again"
    );
    assert_eq!(b.tab_id(venus.id), Some(TabId(1)));

    let before = host.borrow().0.calls().len();
    a.shutdown();
    // Venus is the shell's tab 1 in b; a third shell never opened a tab 1.
    let mut c = engine.shell_host();
    c.close(TabId(1));
    c.show(TabId(1));
    assert_eq!(
        host.borrow().0.calls().len(),
        before,
        "a refused tab has nothing to close, and another shell's tab is not reached"
    );
}

#[test]
fn nested_occlusion_guards_hide_on_first_and_unhide_only_on_last() {
    let mercury = agent("Mercury");
    let (engine, host) = engine();
    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);
    a.on_bounds(rect(500.0));
    let before = host.borrow().calls().len();

    let g_page = engine.occlude(OverlayLayer::WorkspacesPage);
    assert!(engine.is_hidden());
    assert_eq!(engine.occlusion_count(), 1);
    assert_eq!(
        host.borrow().calls()[before..],
        [HostCall::SetBounds(hidden(rect(500.0)))]
    );

    let g_dialog = engine.occlude(OverlayLayer::Dialog);
    let g_annotator = engine.occlude(OverlayLayer::Annotator);
    assert_eq!(engine.occlusion_count(), 3);
    assert!(engine.is_hidden());
    assert_eq!(
        host.borrow().calls().len(),
        before + 1,
        "nested guards must not re-hide"
    );

    // Bounds updated while hidden are remembered, not pushed.
    a.on_bounds(rect(750.0));
    assert_eq!(host.borrow().calls().len(), before + 1);

    drop(g_dialog);
    assert!(engine.is_hidden());
    assert_eq!(engine.occlusion_count(), 2);
    assert_eq!(
        host.borrow().calls().len(),
        before + 1,
        "must not unhide while page and annotator are active"
    );

    drop(g_page);
    assert!(engine.is_hidden());
    assert_eq!(engine.occlusion_count(), 1);
    assert_eq!(host.borrow().calls().len(), before + 1);

    drop(g_annotator);
    assert!(!engine.is_hidden());
    assert_eq!(engine.occlusion_count(), 0);
    assert_eq!(
        host.borrow().calls().last(),
        Some(&HostCall::SetBounds(rect(750.0)))
    );
}

#[test]
fn native_hide_host_toggles_visibility_without_zero_bounds_reflow() {
    let mercury = agent("Mercury");
    let host = SharedHost::new(RecordingHost::with_native_hide());
    let handle = host.handle();
    let engine = Engine::new(Box::new(host));
    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);
    a.on_bounds(rect(500.0));
    let before = handle.borrow().calls().len();

    let g = engine.occlude(OverlayLayer::Popover);
    assert_eq!(
        handle.borrow().calls()[before..],
        [HostCall::SetHidden(true)],
        "must use native set_hidden(true) instead of 0x0 bounds"
    );
    a.on_bounds(rect(650.0));
    assert_eq!(handle.borrow().calls().len(), before + 1);

    drop(g);
    assert_eq!(
        handle.borrow().calls()[before + 1..],
        [HostCall::SetBounds(rect(650.0)), HostCall::SetHidden(false)],
        "must restore updated bounds then unhide"
    );
}

struct ReentrantHost {
    inner: RecordingHost,
    engine: Option<Engine>,
    tabs: RefCell<Option<ShellTabs>>,
    held_guard: RefCell<Option<smithagents_app::engine::OcclusionGuard>>,
    observed_hidden: RefCell<Vec<bool>>,
    reentered: bool,
}

impl ReentrantHost {
    fn new() -> Self {
        Self {
            inner: RecordingHost::with_native_hide(),
            engine: None,
            tabs: RefCell::new(None),
            held_guard: RefCell::new(None),
            observed_hidden: RefCell::new(Vec::new()),
            reentered: false,
        }
    }
}

impl CenterTabHost for ReentrantHost {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.inner.attach(window)
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        self.inner.open(spec, boot)?;
        if !self.reentered {
            self.reentered = true;
            if let Some(engine) = &self.engine {
                let guard = engine.occlude(OverlayLayer::Dialog);
                self.observed_hidden.borrow_mut().push(engine.is_hidden());
                *self.held_guard.borrow_mut() = Some(guard);
            }
            if let Some(tabs) = self.tabs.borrow_mut().as_mut() {
                tabs.set_bounds(rect(888.0));
                tabs.push_theme(&theme_state(Appearance::Light));
            }
        }
        Ok(())
    }
    fn close(&mut self, id: TabId) {
        self.inner.close(id);
    }
    fn show(&mut self, id: TabId) {
        self.inner.show(id);
    }
    fn set_hidden(&mut self, hidden: bool) {
        self.inner.set_hidden(hidden);
    }
    fn supports_native_hide(&self) -> bool {
        self.inner.supports_native_hide()
    }
    fn set_bounds(&mut self, r: PixelRect) {
        self.inner.set_bounds(r);
        if self.reentered {
            if let Some(engine) = &self.engine {
                self.observed_hidden.borrow_mut().push(engine.is_hidden());
                if let Some(tabs) = self.tabs.borrow_mut().as_mut() {
                    tabs.push_theme(&theme_state(Appearance::Dark));
                }
            }
        }
    }
    fn push_theme(&mut self, state: &ThemeState) {
        self.inner.push_theme(state);
    }
    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        self.inner.push_event(id, event);
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        self.inner.open_external(url);
    }
    fn shutdown(&mut self) {
        self.inner.shutdown();
    }
}

#[test]
fn reentrant_host_callbacks_do_not_panic_and_drain_queued_ops_in_fifo_order() {
    let mercury = agent("Mercury");
    let shared = SharedHost::new(ReentrantHost::new());
    let handle = shared.handle();
    let engine = Engine::new(Box::new(shared));
    handle.borrow_mut().engine = Some(engine.clone());
    *handle.borrow_mut().tabs.borrow_mut() = Some(engine.shell_host());

    let mut m = manager(engine.shell_host());
    open(&mut m, &mercury);

    // `open()` acquired an OcclusionGuard reentrantly while host was out,
    // called `set_bounds(888)` (remembered while hidden) and `push_theme(Light)`
    // (queued and drained FIFO). Zero BorrowMutError panics!
    assert!(engine.is_hidden());
    assert_eq!(handle.borrow().observed_hidden.borrow().as_slice(), &[true]);
    assert!(handle
        .borrow()
        .inner
        .calls()
        .contains(&HostCall::PushTheme(theme_state(Appearance::Light))));
    assert!(handle
        .borrow()
        .inner
        .calls()
        .contains(&HostCall::SetHidden(true)));

    // Dropping the guard unhides and triggers set_bounds(888), which itself
    // reentrantly calls `is_hidden()` and `push_theme(Dark)`.
    let guard = handle.borrow_mut().held_guard.borrow_mut().take();
    drop(guard);
    assert!(!engine.is_hidden());
    let calls = handle.borrow().inner.calls().to_vec();
    let bounds_idx = calls
        .iter()
        .position(|c| matches!(c, HostCall::SetBounds(r) if r.w == 888.0))
        .expect("remembered bounds restored on unhide");
    let dark_idx = calls
        .iter()
        .position(|c| matches!(c, HostCall::PushTheme(t) if t.theme == "smith-dark"))
        .expect("reentrant push_theme drained after set_bounds");
    assert!(bounds_idx < dark_idx, "FIFO order: {calls:?}");
}

#[test]
fn shell_tabs_forwards_push_event_for_open_tab_only() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let (engine, host) = engine();
    let mut a = manager(engine.shell_host());
    open(&mut a, &mercury);
    let ev_m = TabEvent::AgentUpdated(mercury.clone());
    let ev_v = TabEvent::AgentClosed { agent_id: venus.id };
    a.push_event(mercury.id, &ev_m);
    a.push_event(venus.id, &ev_v);
    let events: Vec<_> = host
        .borrow()
        .calls()
        .iter()
        .filter(|c| matches!(c, HostCall::PushEvent { .. }))
        .cloned()
        .collect();
    assert_eq!(
        events,
        vec![HostCall::PushEvent {
            id: TabId(1),
            event: ev_m
        }]
    );
}
