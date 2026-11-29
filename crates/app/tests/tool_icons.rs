//! The icon each tool shows: a catalog name, a file its plugin ships (asked
//! of the daemon once per tool and version, held in the shell's state), or
//! the generic one. The cache's own tests are pure; the shell's are headless
//! (`#[gpui_kit::test]`): no real window, no daemon.
//!
//! Every shell test listens to the log, from its start, through [`capture`]:
//! `tracing` records once, for every thread, whether anyone wants a log
//! line, and a test reaching the shell's icon lines with no subscriber could
//! record "never" while another listens.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use common::root::{offline_shells, open_root, recording_engine};
use common::tools::{github_status, github_tools, FakeTools, ToolCall};
use common::ui::open_shell_options;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use smithagents_app::app_root::{AppRoot, AppRootOptions, ShellFactory};
use smithagents_app::link::{LinkError, ToolCommands};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::tool_icons::{
    IconCache, ToolIcon, ICON_FETCH_TIMEOUT, MAX_ICON_BYTES, MAX_ICON_FETCHES,
};
use smithagents_app::workspaces::{WorkspaceId, WORKSPACES_FILE};
use smithagents_client::PluginItemsParams;
use smithagents_core::plugin::{IconRef, ItemsPage, ToolInfo, ValuesPage};

/// An icon file as a plugin ships it.
const SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 12h16"/></svg>"#;

/// Another, for a second version or a second Workspace.
const OTHER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#;

/// Studio's id in the list of Workspaces the switch test writes.
const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";

/// `<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><path
/// d="M0 0h1"/></svg>` in base64, for an image inside an icon.
const NESTED_SVG: &str = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxIiBoZWlnaHQ9IjEiPjxwYXRoIGQ9Ik0wIDBoMSIvPjwvc3ZnPg==";

/// `inner` and a path, in an SVG root that declares the SVG and XLink
/// namespaces.
fn svg_with(inner: &str) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 24 24">{inner}<path d="M0 0h1"/></svg>"#
    )
    .into_bytes()
}

/// An icon of plain shapes, `len` bytes long (a comment pads it).
fn padded(len: usize) -> Vec<u8> {
    let head = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0h1"/><!--"#;
    let tail = "--></svg>";
    let mut text = head.to_owned();
    text.push_str(&" ".repeat(len - head.len() - tail.len()));
    text.push_str(tail);
    assert_eq!(text.len(), len);
    text.into_bytes()
}

/// Files the daemon's check refuses, by the tool that ships each: what
/// GPUI's parser would follow outside the file (no path named exists), a
/// DTD, a style sheet, a file one byte over the limit, and what is heavy to
/// parse or draw only as far as is safe to parse (an arc of radius 1e7 is
/// some 15 curves; [`unparsable_files`] has the ones that are not).
fn refused_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "typed:arc",
            svg_with(r#"<path d="M0 0A1e7 1e7 0 1 1 1e7 0"/>"#),
        ),
        (
            "typed:blur",
            svg_with(r#"<path d="M0 0h1" filter="blur(9) blur(9)"/>"#),
        ),
        (
            "typed:dashes",
            svg_with(r#"<path d="M0 0h1" stroke-dasharray="1 1"/>"#),
        ),
        (
            "typed:layer",
            svg_with(r#"<g opacity="0.5"><path d="M0 0h1"/></g>"#),
        ),
        (
            "typed:strip",
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 4000"><path d="M0 0h1"/></svg>"#
                .to_vec(),
        ),
        ("typed:many", svg_with(&r#"<path d="M0 0h1"/>"#.repeat(512))),
        (
            "typed:image",
            svg_with(r#"<image href="/no/such/file.png" width="1" height="1"/>"#),
        ),
        (
            "typed:xlink",
            svg_with(r#"<image xlink:href="/no/such/file.png" width="1" height="1"/>"#),
        ),
        (
            "typed:entity",
            br#"<!DOCTYPE svg [<!ENTITY a "x">]><svg xmlns="http://www.w3.org/2000/svg"><title>&a;</title><path d="M0 0h1"/></svg>"#.to_vec(),
        ),
        (
            "typed:feimage",
            svg_with(
                r##"<filter id="f"><feImage href="/no/such/file.png"/></filter><path filter="url(#f)" d="M0 0h1"/>"##,
            ),
        ),
        ("typed:use", svg_with(r#"<use href="/no/such/other.svg#x"/>"#)),
        (
            "typed:data",
            svg_with(&format!(
                r#"<image href="data:image/svg+xml;base64,{NESTED_SVG}" width="1" height="1"/>"#
            )),
        ),
        ("typed:style", svg_with("<style>path{fill:red}</style>")),
        ("typed:oversized", padded(MAX_ICON_BYTES + 1)),
    ]
}

fn name(name: &str) -> Option<IconRef> {
    Some(IconRef::Name { name: name.into() })
}

fn file(version: &str) -> Option<IconRef> {
    Some(IconRef::File {
        version: version.into(),
    })
}

/// The GitHub plugin's issues tool, with `icon`.
fn tool_with(icon: Option<IconRef>) -> ToolInfo {
    let mut tool = github_tools().remove(1);
    tool.icon = icon;
    tool
}

/// A tool `id` (`<plugin>:<tool>`) whose icon is a file at `version`.
fn file_tool(id: &str, version: &str) -> ToolInfo {
    let (plugin, tool_id) = id.split_once(':').expect("<plugin>:<tool>");
    let mut tool = tool_with(file(version));
    tool.id = id.into();
    tool.plugin_id = plugin.into();
    tool.tool_id = tool_id.into();
    tool
}

/// The plugin `typed` and `tools`, as the link loads them at connect.
fn loaded(tools: Vec<ToolInfo>) -> Action {
    let mut status = github_status();
    status.id = "typed".into();
    status.name = "Typed".into();
    status.icon = None;
    status.tools = tools.clone();
    Action::PluginsLoaded {
        plugins: vec![status],
        tools,
    }
}

/// Files that would hang GPUI's parser or exhaust memory: an arc split into
/// some 10^11 curves, a circle into millions. ONLY for a test that never
/// parses, even when it fails: the cache's own, whose `answered` runs the
/// daemon's check alone.
fn unparsable_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "typed:huge-arc",
            svg_with(r#"<path d="M0 0A1e70 1e70 0 1 1 1e70 0"/>"#),
        ),
        ("typed:huge-circle", svg_with(r#"<circle r="3e38"/>"#)),
    ]
}

// The cache on its own.

#[test]
fn a_tool_shows_its_catalog_icon_its_file_or_the_generic_one() {
    let cache = IconCache::default();
    assert_eq!(
        cache.icon(&tool_with(name("circle-dot"))),
        ToolIcon::Catalog("icons/circle-dot.svg".into())
    );
    assert_eq!(
        cache.icon(&tool_with(name("no-such-icon"))),
        ToolIcon::Generic
    );
    assert_eq!(
        cache.icon(&tool_with(name("../settings"))),
        ToolIcon::Generic
    );
    assert_eq!(
        cache.icon(&tool_with(name("Circle-Dot"))),
        ToolIcon::Generic
    );
    assert_eq!(cache.icon(&tool_with(None)), ToolIcon::Generic);
    assert_eq!(
        cache.icon(&tool_with(file("v1"))),
        ToolIcon::Generic,
        "until its bytes come"
    );
    assert!(
        cache
            .wanted(&[tool_with(name("circle-dot")), tool_with(None)])
            .is_empty(),
        "only a file is asked for"
    );
}

#[test]
fn a_file_icon_is_fetched_once_per_version() {
    let mut cache = IconCache::default();
    let v1 = [file_tool("typed:issues", "v1")];
    let want = cache.wanted(&v1).remove(0);
    assert_eq!(
        (
            want.tool_id.as_str(),
            want.plugin_id.as_str(),
            want.tool.as_str(),
            want.version.as_str()
        ),
        ("typed:issues", "typed", "issues", "v1")
    );
    cache.started(&want);
    assert!(cache.wanted(&v1).is_empty(), "in flight");
    cache.answered(&want, Ok(SVG.to_vec()));
    assert_eq!(cache.icon(&v1[0]), ToolIcon::File(Arc::from(SVG)));
    assert!(cache.wanted(&v1).is_empty());

    let v2 = [file_tool("typed:issues", "v2")];
    assert_eq!(cache.wanted(&v2).len(), 1, "a new version is asked for");
    assert_eq!(
        cache.icon(&v2[0]),
        ToolIcon::Generic,
        "the bytes of v1 are never drawn for v2"
    );
    let want = cache.wanted(&v2).remove(0);
    cache.started(&want);
    cache.answered(&want, Ok(OTHER_SVG.to_vec()));
    assert_eq!(cache.icon(&v2[0]), ToolIcon::File(Arc::from(OTHER_SVG)));
    assert_eq!(cache.icon(&v1[0]), ToolIcon::Generic, "v2 replaced v1");
}

#[test]
fn one_fetch_per_tool_is_in_flight_at_a_time() {
    let mut cache = IconCache::default();
    let tool = file_tool("typed:issues", "v1");
    // The same tool listed twice is asked for once.
    assert_eq!(cache.wanted(&[tool.clone(), tool.clone()]).len(), 1);
    let want = cache.wanted(&[tool]).remove(0);
    cache.started(&want);
    assert!(
        cache.wanted(&[file_tool("typed:issues", "v2")]).is_empty(),
        "a new version waits for the fetch in flight"
    );
}

#[test]
fn a_failed_or_oversized_icon_draws_the_generic_one_until_the_next_connect() {
    let mut cache = IconCache::default();
    let tools = [
        file_tool("typed:failed", "v1"),
        file_tool("typed:oversized", "v1"),
        file_tool("typed:empty", "v1"),
    ];
    let answers = [Err(()), Ok(vec![b' '; MAX_ICON_BYTES + 1]), Ok(Vec::new())];
    for (want, answer) in cache.wanted(&tools).into_iter().zip(answers) {
        cache.started(&want);
        cache.answered(&want, answer);
    }
    for tool in &tools {
        assert_eq!(cache.icon(tool), ToolIcon::Generic, "{}", tool.id);
    }
    assert!(cache.wanted(&tools).is_empty(), "not asked for again");

    cache.forget_failures();
    assert_eq!(cache.wanted(&tools).len(), 3, "each is asked for again");
}

#[test]
fn an_icon_of_exactly_the_limit_is_held() {
    let mut cache = IconCache::default();
    let tool = file_tool("typed:issues", "v1");
    let want = cache.wanted(std::slice::from_ref(&tool)).remove(0);
    cache.started(&want);
    let bytes = padded(MAX_ICON_BYTES);
    cache.answered(&want, Ok(bytes.clone()));
    assert_eq!(cache.icon(&tool), ToolIcon::File(Arc::from(bytes)));
}

#[test]
fn only_a_file_the_daemons_check_accepts_is_held() {
    let mut cache = IconCache::default();
    let mut files = refused_files();
    files.extend(unparsable_files());
    files.push(("typed:plain", SVG.to_vec()));
    let tools: Vec<_> = files.iter().map(|(id, _)| file_tool(id, "v1")).collect();
    for (want, (_, bytes)) in cache.wanted(&tools).into_iter().zip(files) {
        cache.started(&want);
        cache.answered(&want, Ok(bytes));
    }
    let (plain, refused) = tools.split_last().unwrap();
    let held: Vec<_> = refused
        .iter()
        .filter(|tool| cache.icon(tool) != ToolIcon::Generic)
        .map(|tool| tool.id.as_str())
        .collect();
    assert!(held.is_empty(), "held: {held:?}");
    assert_eq!(cache.icon(plain), ToolIcon::File(Arc::from(SVG)));
    assert!(
        cache.wanted(&tools).is_empty(),
        "a refusal is not asked again"
    );
}

#[test]
fn an_answer_that_was_not_asked_for_is_dropped() {
    let mut cache = IconCache::default();
    let v1 = file_tool("typed:issues", "v1");
    let want = cache.wanted(std::slice::from_ref(&v1)).remove(0);
    // Never started.
    cache.answered(&want, Ok(SVG.to_vec()));
    assert_eq!(cache.icon(&v1), ToolIcon::Generic);

    // Started at v2: an answer for v1 is not what is being asked for.
    let v2 = file_tool("typed:issues", "v2");
    let want_v2 = cache.wanted(std::slice::from_ref(&v2)).remove(0);
    cache.started(&want_v2);
    cache.answered(&want, Ok(SVG.to_vec()));
    assert_eq!(cache.icon(&v1), ToolIcon::Generic);
    assert_eq!(cache.icon(&v2), ToolIcon::Generic);
    assert!(
        cache.wanted(std::slice::from_ref(&v2)).is_empty(),
        "v2 is still in flight"
    );
    cache.answered(&want_v2, Ok(OTHER_SVG.to_vec()));
    assert_eq!(cache.icon(&v2), ToolIcon::File(Arc::from(OTHER_SVG)));
}

#[test]
fn a_debug_print_of_the_cache_holds_no_bytes() {
    let mut cache = IconCache::default();
    let tool = file_tool("typed:issues", "v1");
    let want = cache.wanted(std::slice::from_ref(&tool)).remove(0);
    cache.started(&want);
    cache.answered(&want, Ok(SVG.to_vec()));
    let printed = format!("{cache:?} {:?}", cache.icon(&tool));
    assert!(!printed.contains("svg"), "{printed}");
    assert!(!printed.contains("60, 115"), "{printed}");
    assert!(printed.contains(&SVG.len().to_string()), "{printed}");
}

// The shell's fetches.

/// Log lines written while a test runs.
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

/// Captures this thread's log, at every level, until the guard drops.
fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    (captured, tracing::subscriber::set_default(subscriber))
}

/// The shell, connected, with `tools` for its tool commands, and its state.
fn open_with(
    cx: &mut TestAppContext,
    tools: Option<Rc<dyn ToolCommands>>,
) -> (WindowHandle<Root>, Entity<Shell>, Entity<ShellState>) {
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    open_with_model(cx, model, tools)
}

fn open_with_model(
    cx: &mut TestAppContext,
    model: ShellModel,
    tools: Option<Rc<dyn ToolCommands>>,
) -> (WindowHandle<Root>, Entity<Shell>, Entity<ShellState>) {
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            tool_commands: tools,
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    (window, shell, state)
}

fn dispatch(cx: &mut TestAppContext, state: &Entity<ShellState>, action: Action) {
    state.update(cx, |state, cx| state.dispatch(action, cx));
    cx.run_until_parked();
}

fn icon_of(cx: &mut TestAppContext, state: &Entity<ShellState>, tool: &ToolInfo) -> ToolIcon {
    state.read_with(cx, |state, _| state.tool_icons().icon(tool))
}

fn wanted(cx: &mut TestAppContext, state: &Entity<ShellState>, tool: &ToolInfo) -> usize {
    state.read_with(cx, |state, _| {
        state.tool_icons().wanted(std::slice::from_ref(tool)).len()
    })
}

/// The tools of each icon call, in order.
fn icon_calls(fake: &FakeTools) -> Vec<String> {
    fake.calls
        .borrow()
        .iter()
        .filter_map(|call| match call {
            ToolCall::Icon { plugin, tool } => Some(format!("{plugin}:{tool}")),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn the_shell_fetches_each_file_icon_once(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let fake = Rc::new(FakeTools::default());
    fake.set_icon("typed:issues", Ok((SVG.to_vec(), "v1".into())));
    let (_window, _shell, state) = open_with(cx, Some(fake.clone()));
    let tool = file_tool("typed:issues", "v1");

    dispatch(cx, &state, loaded(vec![tool.clone()]));
    dispatch(cx, &state, Action::ToolsLoaded(vec![tool.clone()]));
    dispatch(cx, &state, Action::ToolsLoaded(vec![tool.clone()]));

    assert_eq!(icon_calls(&fake), ["typed:issues"], "one call in all");
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::File(Arc::from(SVG)));
}

#[gpui_kit::test]
fn a_new_version_is_asked_for_again_and_replaces_the_old_one(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let fake = Rc::new(FakeTools::default());
    fake.set_icon("typed:issues", Ok((SVG.to_vec(), "v1".into())));
    let (_window, _shell, state) = open_with(cx, Some(fake.clone()));
    let v1 = file_tool("typed:issues", "v1");
    dispatch(cx, &state, loaded(vec![v1.clone()]));
    assert_eq!(icon_of(cx, &state, &v1), ToolIcon::File(Arc::from(SVG)));

    fake.set_icon("typed:issues", Ok((OTHER_SVG.to_vec(), "v2".into())));
    let v2 = file_tool("typed:issues", "v2");
    dispatch(cx, &state, Action::ToolsLoaded(vec![v2.clone()]));

    assert_eq!(icon_calls(&fake), ["typed:issues", "typed:issues"]);
    assert_eq!(
        icon_of(cx, &state, &v2),
        ToolIcon::File(Arc::from(OTHER_SVG))
    );
    assert_eq!(icon_of(cx, &state, &v1), ToolIcon::Generic, "replaced");
}

#[gpui_kit::test]
fn a_failed_fetch_is_asked_for_again_only_at_the_next_plugins_load(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let fake = Rc::new(FakeTools::default());
    let (_window, _shell, state) = open_with(cx, Some(fake.clone()));
    let tool = file_tool("typed:issues", "v1");
    // FakeTools answers the daemon's icon_not_found.
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::Generic);

    dispatch(cx, &state, Action::ToolsLoaded(vec![tool.clone()]));
    assert_eq!(icon_calls(&fake).len(), 1, "a failure is not asked again");

    fake.set_icon("typed:issues", Ok((SVG.to_vec(), "v1".into())));
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert_eq!(icon_calls(&fake).len(), 2, "the next load asks again");
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::File(Arc::from(SVG)));
}

#[gpui_kit::test]
fn offline_nothing_is_asked(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let (_window, _shell, state) = open_with(cx, None);
    let tool = file_tool("typed:issues", "v1");
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::Generic);
    assert_eq!(wanted(cx, &state, &tool), 1, "never started");
}

#[gpui_kit::test]
fn icons_are_asked_for_once_the_link_is_connected(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let fake = Rc::new(FakeTools::default());
    fake.set_icon("typed:issues", Ok((SVG.to_vec(), "v1".into())));
    // As at a connect: the link sends the plugins, then Connected, and its
    // commands work only from then on.
    let (_window, _shell, state) = open_with_model(cx, ShellModel::new(), Some(fake.clone()));
    let tool = file_tool("typed:issues", "v1");
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert!(icon_calls(&fake).is_empty(), "not yet connected");

    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(icon_calls(&fake), ["typed:issues"]);
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::File(Arc::from(SVG)));
}

#[gpui_kit::test]
fn what_cannot_be_drawn_is_the_generic_icon_and_is_never_logged(cx: &mut TestAppContext) {
    let (log, _guard) = capture();
    let fake = Rc::new(FakeTools::default());
    // Each holds this marker, which must never reach the log.
    let marker = "MARKER-7f3a";
    let mut oversized = format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><!--{marker}");
    oversized.push_str(&" ".repeat(MAX_ICON_BYTES));
    oversized.push_str("--></svg>");
    let replies = [
        ("typed:oversized", oversized.into_bytes()),
        ("typed:empty", Vec::new()),
        (
            "typed:text",
            format!("{marker} is not an icon").into_bytes(),
        ),
        (
            "typed:broken",
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><{marker}").into_bytes(),
        ),
        ("typed:binary", {
            let mut gzip = vec![0x1f, 0x8b, 0x08, 0x00];
            gzip.extend_from_slice(marker.as_bytes());
            gzip
        }),
    ];
    let mut tools = Vec::new();
    for (id, bytes) in replies {
        fake.set_icon(id, Ok((bytes, "v1".into())));
        tools.push(file_tool(id, "v1"));
    }
    let (_window, _shell, state) = open_with(cx, Some(fake.clone()));

    dispatch(cx, &state, loaded(tools.clone()));
    dispatch(cx, &state, Action::ToolsLoaded(tools.clone()));

    assert_eq!(icon_calls(&fake).len(), tools.len(), "each asked once");
    let text = log.text();
    for tool in &tools {
        assert_eq!(icon_of(cx, &state, tool), ToolIcon::Generic, "{}", tool.id);
        assert!(
            text.lines()
                .any(|line| line.contains(&tool.id) && line.contains("generic icon")),
            "{}: {text}",
            tool.id
        );
    }
    assert!(!text.contains(marker), "{text}");
}

/// What an icon call answers: the bytes and the version the daemon tags
/// them with.
type IconReply = Result<(Vec<u8>, String), LinkError>;

/// Tool commands whose icon calls wait until the test answers them, oldest
/// first; the other commands wait for ever.
#[derive(Default)]
struct HeldIcons {
    asked: RefCell<Vec<String>>,
    pending: RefCell<VecDeque<oneshot::Sender<IconReply>>>,
    /// A clone lives in each icon call's future until the future is dropped.
    alive: Rc<()>,
}

impl HeldIcons {
    /// The oldest icon call still waiting; a call given up on waits no more.
    fn oldest(&self) -> oneshot::Sender<IconReply> {
        let mut pending = self.pending.borrow_mut();
        loop {
            let sender = pending
                .pop_front()
                .expect("an icon call waits for an answer");
            if !sender.is_canceled() {
                return sender;
            }
        }
    }

    fn answer(&self, bytes: &[u8], version: &str) {
        let _ = self.oldest().send(Ok((bytes.to_vec(), version.to_owned())));
    }

    /// Answers the oldest icon call still waiting with a failure, as the
    /// link of a session that has ended does.
    fn fail(&self) {
        let _ = self.oldest().send(Err(LinkError::Stopped));
    }

    /// The icon calls whose futures are not dropped yet.
    fn futures_alive(&self) -> usize {
        Rc::strong_count(&self.alive) - 1
    }
}

impl ToolCommands for HeldIcons {
    fn plugin_items(
        &self,
        _plugin: &str,
        _resource: &str,
        _params: PluginItemsParams,
    ) -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn plugin_values(
        &self,
        _plugin: &str,
        _resource: &str,
        _field: &str,
    ) -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>> {
        futures::future::pending().boxed_local()
    }

    fn tool_icon(&self, plugin: &str, tool: &str) -> LocalBoxFuture<'static, IconReply> {
        self.asked.borrow_mut().push(format!("{plugin}:{tool}"));
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push_back(tx);
        let alive = self.alive.clone();
        async move {
            let _alive = alive;
            rx.await.unwrap_or(Err(LinkError::Stopped))
        }
        .boxed_local()
    }
}

#[gpui_kit::test]
fn an_answer_for_a_version_the_tool_no_longer_names_is_dropped(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let held = Rc::new(HeldIcons::default());
    let (_window, _shell, state) = open_with(cx, Some(held.clone()));
    let (v1, v2) = (
        file_tool("typed:issues", "v1"),
        file_tool("typed:issues", "v2"),
    );
    dispatch(cx, &state, loaded(vec![v1.clone()]));
    // The tool names v2 while v1 is still being fetched: one fetch at a time.
    dispatch(cx, &state, Action::ToolsLoaded(vec![v2.clone()]));
    assert_eq!(held.asked.borrow().len(), 1);

    held.answer(SVG, "v1");
    cx.run_until_parked();
    assert_eq!(icon_of(cx, &state, &v2), ToolIcon::Generic);
    assert_eq!(
        icon_of(cx, &state, &v1),
        ToolIcon::Generic,
        "the answer for v1 is not kept"
    );
    assert_eq!(held.asked.borrow().len(), 2, "v2 is asked for now");

    held.answer(OTHER_SVG, "v2");
    cx.run_until_parked();
    assert_eq!(
        icon_of(cx, &state, &v2),
        ToolIcon::File(Arc::from(OTHER_SVG))
    );
    assert_eq!(held.futures_alive(), 0);
}

#[gpui_kit::test]
fn an_answer_after_the_shell_went_away_goes_nowhere(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let held = Rc::new(HeldIcons::default());
    let (window, shell, state) = open_with(cx, Some(held.clone()));
    dispatch(cx, &state, loaded(vec![file_tool("typed:issues", "v1")]));
    assert_eq!(held.futures_alive(), 1, "asked, not answered");

    let weak = state.downgrade();
    drop((shell, state));
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(weak.upgrade().is_none(), "the shell's state is gone");

    held.answer(SVG, "v1");
    cx.run_until_parked();
    assert_eq!(held.futures_alive(), 0, "the fetch ended with its answer");
}

#[gpui_kit::test]
fn a_file_the_daemons_check_refuses_draws_the_generic_icon(cx: &mut TestAppContext) {
    let (log, _guard) = capture();
    let fake = Rc::new(FakeTools::default());
    let mut tools = Vec::new();
    for (id, bytes) in refused_files() {
        fake.set_icon(id, Ok((bytes, "v1".into())));
        tools.push(file_tool(id, "v1"));
    }
    fake.set_icon("typed:plain", Ok((SVG.to_vec(), "v1".into())));
    let plain = file_tool("typed:plain", "v1");
    tools.push(plain.clone());
    let (_window, _shell, state) = open_with(cx, Some(fake.clone()));

    dispatch(cx, &state, loaded(tools.clone()));
    dispatch(cx, &state, Action::ToolsLoaded(tools.clone()));

    assert_eq!(icon_calls(&fake).len(), tools.len(), "each asked once");
    let held: Vec<_> = tools[..tools.len() - 1]
        .iter()
        .filter(|tool| icon_of(cx, &state, tool) != ToolIcon::Generic)
        .map(|tool| tool.id.clone())
        .collect();
    assert!(held.is_empty(), "held: {held:?}");
    assert_eq!(
        icon_of(cx, &state, &plain),
        ToolIcon::File(Arc::from(SVG)),
        "plain shapes still draw"
    );
    let text = log.text();
    assert!(!text.contains("/no/such"), "{text}");
    assert!(!text.contains("base64"), "{text}");
}

#[gpui_kit::test]
fn a_fetch_that_never_answers_fails_and_is_asked_again_at_the_next_load(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let held = Rc::new(HeldIcons::default());
    let (_window, _shell, state) = open_with(cx, Some(held.clone()));
    let tool = file_tool("typed:issues", "v1");
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert_eq!(held.asked.borrow().len(), 1);

    cx.executor().advance_clock(ICON_FETCH_TIMEOUT);
    cx.run_until_parked();
    assert_eq!(held.futures_alive(), 0, "the fetch is given up on");
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::Generic);
    assert_eq!(
        wanted(cx, &state, &tool),
        0,
        "it failed: not in flight, not asked"
    );
    dispatch(cx, &state, Action::ToolsLoaded(vec![tool.clone()]));
    assert_eq!(held.asked.borrow().len(), 1);

    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert_eq!(held.asked.borrow().len(), 2, "the next load asks again");
    held.answer(SVG, "v1");
    cx.run_until_parked();
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::File(Arc::from(SVG)));
}

#[gpui_kit::test]
fn at_most_four_icon_fetches_run_at_once(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let held = Rc::new(HeldIcons::default());
    let (_window, _shell, state) = open_with(cx, Some(held.clone()));
    let tools: Vec<_> = (0..10)
        .map(|i| file_tool(&format!("typed:tool{i}"), "v1"))
        .collect();
    dispatch(cx, &state, loaded(tools.clone()));
    assert_eq!(held.asked.borrow().len(), MAX_ICON_FETCHES);
    assert_eq!(MAX_ICON_FETCHES, 4);

    let mut answers = 0;
    while answers < tools.len() {
        held.answer(SVG, "v1");
        answers += 1;
        cx.run_until_parked();
        let in_flight = held.asked.borrow().len() - answers;
        assert!(in_flight <= MAX_ICON_FETCHES, "{in_flight} at once");
        assert_eq!(in_flight, held.futures_alive());
    }
    assert_eq!(held.asked.borrow().len(), tools.len(), "each asked once");
    for tool in &tools {
        assert_eq!(
            icon_of(cx, &state, tool),
            ToolIcon::File(Arc::from(SVG)),
            "{}",
            tool.id
        );
    }
}

#[gpui_kit::test]
fn a_tool_listed_twice_is_asked_for_once(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let held = Rc::new(HeldIcons::default());
    let (_window, _shell, state) = open_with(cx, Some(held.clone()));
    // A daemon that breaks its own rule: one id at two versions.
    let (first, second) = (
        file_tool("typed:issues", "v1"),
        file_tool("typed:issues", "v2"),
    );
    dispatch(cx, &state, loaded(vec![first.clone(), second]));
    assert_eq!(*held.asked.borrow(), ["typed:issues"]);

    held.answer(SVG, "v1");
    cx.run_until_parked();
    assert_eq!(held.asked.borrow().len(), 1, "not asked again");
    assert_eq!(icon_of(cx, &state, &first), ToolIcon::File(Arc::from(SVG)));
}

#[gpui_kit::test]
fn a_failure_from_before_a_reconnect_is_asked_again_at_connected(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let held = Rc::new(HeldIcons::default());
    let (_window, _shell, state) = open_with(cx, Some(held.clone()));
    let tool = file_tool("typed:issues", "v1");
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    assert_eq!(held.asked.borrow().len(), 1);

    // The link reconnects: the new session's plugins come, then the old
    // session's fetch fails, then the new session is connected.
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(cx, &state, loaded(vec![tool.clone()]));
    held.fail();
    cx.run_until_parked();
    assert_eq!(held.asked.borrow().len(), 1, "not while reconnecting");
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));

    assert_eq!(held.asked.borrow().len(), 2, "asked again once connected");
    held.answer(SVG, "v1");
    cx.run_until_parked();
    assert_eq!(icon_of(cx, &state, &tool), ToolIcon::File(Arc::from(SVG)));
}

/// Writes `<home>/app-workspaces.json`: local, then Studio.
fn write_list(home: &Path) {
    let list = serde_json::json!({"version": 1, "last_opened": null,
        "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                       {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}}]});
    fs::write(home.join(WORKSPACES_FILE), list.to_string()).unwrap();
}

fn shell_state(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> Entity<ShellState> {
    root.read_with(cx, |root, cx| root.shell().read(cx).state().clone())
}

#[gpui_kit::test]
fn a_switch_never_draws_one_workspaces_icon_for_anothers_tool(cx: &mut TestAppContext) {
    let (_log, _guard) = capture();
    let home = tempfile::tempdir().unwrap();
    write_list(home.path());
    // Both Workspaces have the tool `typed:issues` at the same version, with
    // other bytes. Local's daemon answers only when the test says so.
    let local_tools = Rc::new(HeldIcons::default());
    let studio_tools = Rc::new(FakeTools::default());
    studio_tools.set_icon("typed:issues", Ok((OTHER_SVG.to_vec(), "v1".into())));
    let (mut offline, _) = offline_shells(home.path(), |_| vec![]);
    let local = home.path().to_owned();
    let (for_local, for_studio) = (local_tools.clone(), studio_tools.clone());
    let shells: ShellFactory = Box::new(move |folder| {
        let mut options = offline(folder);
        let tools: Rc<dyn ToolCommands> = if folder == local {
            for_local.clone()
        } else {
            for_studio.clone()
        };
        options.tool_commands = Some(tools);
        options
    });
    let (tab_host, _, _) = recording_engine();
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.path().to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
        },
    );
    cx.run_until_parked();
    let tool = file_tool("typed:issues", "v1");
    let local_state = shell_state(cx, &root);
    dispatch(cx, &local_state, loaded(vec![tool.clone()]));
    assert_eq!(local_tools.asked.borrow().len(), 1);
    drop(local_state);

    let studio = WorkspaceId::parse(STUDIO).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.open_workspace(&studio, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    // Local's answer comes after its shell went away.
    local_tools.answer(SVG, "v1");
    cx.run_until_parked();
    assert_eq!(local_tools.futures_alive(), 0);

    let studio_state = shell_state(cx, &root);
    assert_eq!(
        icon_of(cx, &studio_state, &tool),
        ToolIcon::Generic,
        "nothing of local's icons is in Studio's shell"
    );
    dispatch(cx, &studio_state, loaded(vec![tool.clone()]));
    assert_eq!(icon_calls(&studio_tools), ["typed:issues"]);
    assert_eq!(
        icon_of(cx, &studio_state, &tool),
        ToolIcon::File(Arc::from(OTHER_SVG))
    );
}
