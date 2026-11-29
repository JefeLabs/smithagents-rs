//! What the tab lifecycle ([`TabManager`]) over the [`PlaceholderHost`]
//! logs: the page and the redacted script, never the daemon's token. No
//! GPUI.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. In a
//! binary whose other tests run the same `TabManager` code on their own
//! threads, without a subscriber, that record can say "never" while this test
//! listens, and the line is lost: a token logged there would go unseen.

mod common;

use std::sync::{Arc, Mutex};

use common::ui::{agent, theme_state};
use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use smithagents_app::model::Effect;
use smithagents_app::tabs::{PlaceholderHost, TabManager};
use smithagents_center_host::PixelRect;
use smithagents_core::agent::Agent;
use smithagents_core::daemon::DaemonToken;
use smithagents_core::ids::AgentId;
use smithagents_theme::tokens::Appearance;

const PORT: u16 = 4123;
const TOKEN: &str = "tok-SECRET-first-4123";
const NEW_PORT: u16 = 4999;
const NEW_TOKEN: &str = "tok-SECRET-second-4999";
const ORIGIN: &str = "smithagents://app";

/// [`TOKEN`] as the manager takes it.
static FIRST: std::sync::LazyLock<DaemonToken> = std::sync::LazyLock::new(|| TOKEN.into());

fn conn() -> Option<(u16, &'static DaemonToken)> {
    Some((PORT, &*FIRST))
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

fn lookup(agents: &[Agent]) -> impl Fn(AgentId) -> Option<Agent> + '_ {
    move |id| agents.iter().find(|a| a.id == id).cloned()
}

struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

/// Collects formatted `tracing` output.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

#[test]
fn the_placeholder_host_logs_the_page_and_the_redacted_script_never_the_token() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();

    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let agents = vec![mercury.clone(), venus.clone()];
    tracing::subscriber::with_default(subscriber, || {
        let mut m = TabManager::new(
            PlaceholderHost,
            ORIGIN.into(),
            theme_state(Appearance::Dark),
        );
        m.attach(&NoWindow).unwrap();
        m.on_bounds(rect(800.0));
        for a in &agents {
            m.handle(Effect::OpenCenterTab(a.id), Some(a), conn())
                .unwrap();
        }
        m.handle(Effect::FocusCenterTab(mercury.id), None, None)
            .unwrap();
        m.set_theme(theme_state(Appearance::Light));
        assert!(m.open_external("https://example.com/"));
        assert!(m
            .on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &lookup(&agents))
            .is_empty());
        m.handle(Effect::CloseCenterTab(venus.id), None, None)
            .unwrap();
        // Failures are logged by the shell with the error's text.
        let err = m
            .handle(Effect::OpenCenterTab(venus.id), Some(&venus), None)
            .unwrap_err();
        tracing::warn!(%err, ?err, "logged like the shell does");
    });

    let log = captured.text();
    assert!(
        log.contains("smithagents://app/index.html"),
        "the page url is logged:\n{log}"
    );
    assert!(log.contains("REDACTED"), "the redacted script is logged");
    assert!(log.contains(&format!("http://127.0.0.1:{PORT}")));
    assert!(log.contains(&format!("http://127.0.0.1:{NEW_PORT}")));
    assert!(log.contains("https://example.com/"));
    assert!(!log.contains(TOKEN), "the first token leaked:\n{log}");
    assert!(!log.contains(NEW_TOKEN), "the second token leaked:\n{log}");
}
