//! The icon each tool shows: a name from the app's catalog, or the generic
//! one. An icon FILE a plugin ships is not drawn, and its bytes are never
//! asked for: an SVG parser follows multipliers no check of the file can
//! bound (the plan's decision 14), so a tool whose icon is a file shows the
//! generic icon. The cache's own test is pure; the shell's is headless
//! (`#[gpui_kit::test]`): no real window, no daemon. Last, a scan of the
//! app's sources keeps any later change from handing bytes to the SVG
//! parser, and one of the files this plan added or changed keeps them to
//! one opener of a link, with no image and no program. The app's own
//! catalog is read through the daemon's check of an icon file, as the guide
//! says it passes.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::{Path, PathBuf};
use std::rc::Rc;

use common::tools::{github_status, github_tools, FakeTools, ToolCall};
use common::ui::open_shell_options;
use gpui_kit::assets::IconName;
use gpui_kit::base::Root;
use gpui_kit::AssetSource as _;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use smithagents_app::assets::AppAssets;
use smithagents_app::link::ToolCommands;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::tool_icons::{IconCache, ToolIcon};
use smithagents_core::plugin::{IconRef, ToolInfo};
use smithagents_plugin_host::{check_svg, IconError};

/// An icon file as a plugin ships it.
const SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 12h16"/></svg>"#;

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

/// A tool `id` (`<plugin>:<tool>`) with `icon`.
fn typed_tool(id: &str, icon: Option<IconRef>) -> ToolInfo {
    let (plugin, tool_id) = id.split_once(':').expect("<plugin>:<tool>");
    let mut tool = tool_with(icon);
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

#[test]
fn a_tool_shows_its_catalog_icon_or_the_generic_one() {
    let cache = IconCache::default();
    assert_eq!(
        cache.icon(&tool_with(name("circle-dot"))),
        ToolIcon::Catalog("icons/circle-dot.svg".into())
    );
    for unknown in ["no-such-icon", "../settings", "Circle-Dot", ""] {
        assert_eq!(
            cache.icon(&tool_with(name(unknown))),
            ToolIcon::Generic,
            "{unknown:?}"
        );
    }
    assert_eq!(cache.icon(&tool_with(None)), ToolIcon::Generic);
    assert_eq!(
        cache.icon(&tool_with(file("v1"))),
        ToolIcon::Generic,
        "a file is not drawn"
    );
}

/// The shell, not yet connected, with `tools` for its tool commands, and
/// its state.
fn open_with(
    cx: &mut TestAppContext,
    tools: Rc<dyn ToolCommands>,
) -> (WindowHandle<Root>, Entity<Shell>, Entity<ShellState>) {
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: ShellModel::new(),
            tool_commands: Some(tools),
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

/// How many times the tools' commands were asked for an icon's bytes.
fn icon_requests(fake: &FakeTools) -> usize {
    fake.calls
        .borrow()
        .iter()
        .filter(|call| matches!(call, ToolCall::Icon { .. }))
        .count()
}

#[gpui_kit::test]
fn a_file_icon_shows_the_generic_icon_and_its_bytes_are_never_asked_for(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeTools::default());
    // The daemon would answer: the shell must not ask.
    fake.set_icon("typed:files", Ok((SVG.to_vec(), "v1".into())));
    let (_window, _shell, state) = open_with(cx, fake.clone());
    let filed = typed_tool("typed:files", file("v1"));
    let named = typed_tool("typed:named", name("git-branch"));
    let tools = vec![filed.clone(), named.clone()];

    // A connect: the plugins, then Connected.
    dispatch(cx, &state, loaded(tools.clone()));
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(icon_requests(&fake), 0, "at connect");
    dispatch(cx, &state, loaded(tools.clone()));
    assert_eq!(icon_requests(&fake), 0, "after PluginsLoaded");
    dispatch(cx, &state, Action::ToolsLoaded(tools.clone()));
    assert_eq!(icon_requests(&fake), 0, "after ToolsLoaded");
    // A reconnect.
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    dispatch(cx, &state, loaded(tools.clone()));
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(icon_requests(&fake), 0, "after a reconnect");

    assert_eq!(icon_of(cx, &state, &filed), ToolIcon::Generic);
    assert_eq!(
        icon_of(cx, &state, &named),
        ToolIcon::Catalog("icons/git-branch.svg".into()),
        "a catalog name still draws"
    );
    let unknown = typed_tool("typed:named", name("no-such-icon"));
    assert_eq!(icon_of(cx, &state, &unknown), ToolIcon::Generic);
}

// The scan of the app's sources.

/// What hands bytes to GPUI's SVG parser, or names it, once a code line's
/// whitespace is taken out: an icon or svg element built from bytes
/// (`Icon::data`, `Svg::data`, any `.data(` call), one read from a file
/// (`.external_path(`), an image decoded as an SVG (`ImageFormat::Svg`), and
/// the parser itself (`parse_svg`, `render_single_frame`, `render_parsed`,
/// `SvgRenderer`, `svg_renderer`, `usvg`, `resvg`).
const REFUSED: [&str; 12] = [
    "Icon::data",
    "Svg::data",
    ".data(",
    ".external_path(",
    "ImageFormat::Svg",
    "parse_svg",
    "render_single_frame",
    "render_parsed",
    "SvgRenderer",
    "svg_renderer",
    "usvg",
    "resvg",
];

/// Whether `line` is code that hands bytes to the SVG parser or names it.
/// A comment is allowed (a line whose code starts with `//`, a doc line
/// among them); nothing else is.
fn is_refused(line: &str) -> bool {
    names_one_of(line, &REFUSED)
}

/// Whether `line` is code (not a comment) that holds one of `names` once its
/// whitespace is taken out.
fn names_one_of(line: &str, names: &[&str]) -> bool {
    if line.trim_start().starts_with("//") {
        return false;
    }
    let code: String = line.split_whitespace().collect();
    names.iter().any(|name| code.contains(name))
}

/// The files this plan added or changed in the app that show what plugins
/// supply: their tools, records and details.
const PLAN_FILES: [&str; 16] = [
    "detail_vm.rs",
    "filters_vm.rs",
    "link/tools.rs",
    "plugins_model.rs",
    "record_actions_vm.rs",
    "shell.rs",
    "table_vm.rs",
    "tool_icons.rs",
    "tools_vm.rs",
    "views/bottom_pane.rs",
    "views/filter_bar.rs",
    "views/rail.rs",
    "views/record_pane.rs",
    "views/record_pane/actions.rs",
    "views/tool_table.rs",
    "views/tool_view.rs",
];

/// What draws an image or starts a program: an image element or source, an
/// image built in code, a command run.
const NEVER_IN_PLAN_FILES: [&str; 4] = ["img(", "ImageSource", "Image::", "Command::new"];

/// The one call that opens something outside the app.
const OPENS: &str = "open_url(";

/// Every `.rs` file under `dir`, into `found`.
fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn no_app_source_hands_bytes_to_the_svg_parser() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    rust_sources(&src, &mut sources);
    assert!(
        sources.contains(&src.join("tool_icons.rs")),
        "the sources were not found under {}",
        src.display()
    );
    let mut found = Vec::new();
    for source in &sources {
        let text = std::fs::read_to_string(source).unwrap();
        for (n, line) in text.lines().enumerate() {
            if is_refused(line) {
                found.push(format!("{}:{}: {}", source.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the app draws icons from its own catalog only: a plugin's SVG must \
         not reach GPUI's SVG parser (the plan's decision 14):\n{}",
        found.join("\n")
    );
}

#[test]
fn what_plugins_supply_opens_one_link_and_draws_no_image() {
    // A tripwire for the plan that adds host actions: what a plugin supplies
    // reaches the system only through the record pane's one opener, behind
    // `detail_link`, and nothing in these files draws an image or runs a
    // program. A change here is meant to be made on purpose.
    for file in ["views/rail.rs", "shell.rs"] {
        assert!(PLAN_FILES.contains(&file), "{file} is scanned");
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut opens = Vec::new();
    let mut found = Vec::new();
    for file in PLAN_FILES {
        let path = src.join(file);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{} is not there: {e}", path.display()));
        for (n, line) in text.lines().enumerate() {
            let at = format!("{file}:{}: {}", n + 1, line.trim());
            if names_one_of(line, &[OPENS]) {
                opens.push(at.clone());
            }
            if names_one_of(line, &NEVER_IN_PLAN_FILES) {
                found.push(at);
            }
        }
    }
    assert!(
        found.is_empty(),
        "no image and no program in what shows a plugin's data:\n{}",
        found.join("\n")
    );
    assert_eq!(opens.len(), 1, "one opener: {opens:?}");
    assert!(
        opens[0].starts_with("views/record_pane.rs:")
            && opens[0].ends_with("cx.open_url(address);"),
        "the record pane's open_link is the one opener: {opens:?}"
    );
    let record_pane = std::fs::read_to_string(src.join("views/record_pane.rs")).unwrap();
    let opener = record_pane
        .find("fn open_link(")
        .expect("the record pane has its open_link");
    let call = record_pane.find("cx.open_url(address);").unwrap();
    assert!(
        call > opener && !record_pane[opener..call].contains("\nfn "),
        "the opener is inside open_link"
    );
    // The scan sees each form, and skips comments.
    for line in [
        "img(path)",
        "let source = ImageSource::from(bytes);",
        "Image :: from_bytes(format, bytes)",
        "std::process::Command::new(\"open\")",
    ] {
        assert!(names_one_of(line, &NEVER_IN_PLAN_FILES), "{line}");
    }
    assert!(!names_one_of("// cx.open_url(url)", &[OPENS]));
}

#[test]
fn the_scan_sees_each_way_of_writing_one_and_skips_comments() {
    for line in [
        "ToolIcon::File(bytes) => Icon::default().data(bytes),",
        "svg().data(&bytes)",
        "Icon::empty() . data ( &bytes )",
        "let svg = Svg::data(svg(), &bytes);",
        "svg().external_path(path)",
        "Image::from_bytes(ImageFormat::Svg, bytes)",
        "renderer.parse_svg(&bytes)",
        "cx.svg_renderer().render_single_frame(&bytes, 1.0)",
        "use gpui_kit::SvgRenderer;",
    ] {
        assert!(is_refused(line), "{line}");
    }
    for line in [
        "/// `Icon::data` would hand the bytes to the parser.",
        "    // no `.data(` here",
        "ToolIcon::Catalog(path) => Icon::empty().path(path.clone()),",
        "Icon::new(GENERIC_TOOL_ICON)",
    ] {
        assert!(!is_refused(line), "{line}");
    }
}

/// The kit's own icons that give their size with a unit (`width="24px"`),
/// which the daemon's check of an icon file refuses.
const KITS_REFUSED: [&str; 5] = [
    "resize-corner",
    "window-close",
    "window-maximize",
    "window-minimize",
    "window-restore",
];

#[test]
fn every_catalog_icon_passes_the_daemons_check_but_the_kits_five() {
    // The guide's sentence on the app's catalog. Only the app's own icons
    // are read, through the daemon's check (an XML reader in core), never
    // GPUI's SVG parser.
    let paths = AppAssets.list("icons/").unwrap();
    assert_eq!(paths.len(), IconName::ALL.len(), "the whole catalog");
    let mut refused = Vec::new();
    for path in &paths {
        let bytes = AppAssets
            .load(path)
            .unwrap()
            .unwrap_or_else(|| panic!("{path} is not served"));
        if let Err(why) = check_svg(&bytes) {
            let name = path
                .strip_prefix("icons/")
                .and_then(|name| name.strip_suffix(".svg"))
                .unwrap_or(path);
            refused.push((name.to_owned(), why));
        }
    }
    let names: Vec<&str> = refused.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, KITS_REFUSED, "refused: {refused:?}");
    assert!(
        refused
            .iter()
            .all(|(_, why)| matches!(why, IconError::Proportions)),
        "each for its size: {refused:?}"
    );
}
