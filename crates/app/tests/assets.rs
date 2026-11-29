//! The app's asset source: the whole catalog `gpui-kit-assets` bundles, and
//! the catalog names a tool's icon may draw.

use gpui_kit::assets::IconName;
use gpui_kit::AssetSource as _;
use smithagents_app::assets::{catalog_icon_path, AppAssets, GENERIC_TOOL_ICON};

#[test]
fn the_app_source_serves_the_whole_catalog() {
    for icon in [
        IconName::Lightbulb,
        IconName::MessageSquarePlus,
        IconName::Settings,
        IconName::GitPullRequest,
        IconName::CircleDot,
        IconName::GitBranch,
        IconName::Github,
        IconName::Puzzle,
    ] {
        let path = icon.path();
        let bytes = AppAssets
            .load(&path)
            .unwrap()
            .unwrap_or_else(|| panic!("{path} is not served"));
        assert!(String::from_utf8_lossy(&bytes).contains("<svg"), "{path}");
    }
    // Every icon the catalog names, not only the Kit's defaults.
    for icon in IconName::ALL {
        let path = icon.path();
        assert!(
            matches!(AppAssets.load(&path), Ok(Some(_))),
            "{path} is not served"
        );
    }
    assert_eq!(
        AppAssets.list("icons/").unwrap().len(),
        IconName::ALL.len(),
        "the listing is the catalog"
    );
    // An unknown path is "not here", not an error.
    assert!(matches!(AppAssets.load("icons/no-such-icon.svg"), Ok(None)));
    assert!(matches!(AppAssets.load("../Cargo.toml"), Ok(None)));
}

#[test]
fn a_catalog_name_is_drawn_only_when_the_catalog_has_it() {
    assert_eq!(
        catalog_icon_path("git-pull-request").as_deref(),
        Some("icons/git-pull-request.svg")
    );
    assert_eq!(
        catalog_icon_path("github").as_deref(),
        Some("icons/github.svg")
    );
    let long = "a".repeat(65);
    for name in [
        "no-such-icon",
        "",
        "Git-Branch",
        "../settings",
        "icons/x",
        "git_branch",
        "x.svg",
        "1password",
        "-x",
        long.as_str(),
    ] {
        assert_eq!(catalog_icon_path(name), None, "{name:?}");
    }
}

#[test]
fn the_generic_tool_icon_is_the_puzzle_and_is_served() {
    assert_eq!(GENERIC_TOOL_ICON, IconName::Puzzle);
    assert!(matches!(
        AppAssets.load(&GENERIC_TOOL_ICON.path()),
        Ok(Some(_))
    ));
}
