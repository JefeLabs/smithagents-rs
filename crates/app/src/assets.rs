//! The app's one asset source, [`AppAssets`]: the whole icon catalog that
//! `gpui-kit-assets` bundles ([`gpui_kit::assets::AllAssets`]: Lucide's
//! icons and the few the Kit keeps of its own), so a plugin's tool may name
//! any of them ([`catalog_icon_path`]). `run` registers it; an icon it does
//! not serve draws blank.
//!
//! The icons are embedded from the pinned `gpui-kit-assets` catalog, so no
//! copy of an SVG lives in this repository. A release build carries all
//! 1,830 (about 0.7 MiB of SVG text; the Kit measures about 1 MiB more in a
//! binary than its default icons); a debug build reads them from the pinned
//! crate's folder. Lucide's license (ISC) is in
//! `crates/app/licenses/LICENSE-LUCIDE`.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::OnceLock;

use gpui_kit::assets::{AllAssets, IconName};
use gpui_kit::{AssetSource, SharedString};

/// The longest catalog name a tool may give.
const MAX_CATALOG_NAME: usize = 64;

/// Drawn for a tool with no icon, an unknown name or a file not drawn.
pub const GENERIC_TOOL_ICON: IconName = IconName::Puzzle;

/// The app's asset source: the whole catalog `gpui-kit-assets` bundles.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    /// A path the catalog does not have is `Ok(None)`, the `AssetSource`
    /// answer for "not here" (gpui-component warns about a blank icon only
    /// then); the Kit's own source answers it with an error.
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        Ok(AllAssets::get(path).map(|file| file.data))
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = AllAssets.list(path)?;
        paths.sort();
        Ok(paths)
    }
}

/// `icons/<name>.svg` when `name` matches `^[a-z][a-z0-9-]{0,63}$` and the
/// catalog has it. A name is data from a plugin: anything else (a path, an
/// empty or long name, upper case) is `None`, and the tool draws
/// [`GENERIC_TOOL_ICON`].
pub fn catalog_icon_path(name: &str) -> Option<SharedString> {
    if !well_formed_name(name) {
        return None;
    }
    catalog().get(format!("icons/{name}.svg").as_str()).cloned()
}

/// Whether `name` matches `^[a-z][a-z0-9-]{0,63}$`.
fn well_formed_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_CATALOG_NAME
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Every path the catalog serves, read once.
fn catalog() -> &'static HashSet<SharedString> {
    static CATALOG: OnceLock<HashSet<SharedString>> = OnceLock::new();
    CATALOG.get_or_init(|| AllAssets::iter().map(SharedString::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pattern on its own: every name the catalog lookup refuses also
    /// misses the catalog, so only this shows the pattern holds.
    #[test]
    fn a_catalog_name_must_match_the_pattern() {
        let longest = "a".repeat(MAX_CATALOG_NAME);
        for name in ["a", "git-branch", "x1-2", "a-", longest.as_str()] {
            assert!(well_formed_name(name), "{name:?}");
        }
        let long = "a".repeat(MAX_CATALOG_NAME + 1);
        for name in [
            "",
            "A",
            "Git-Branch",
            "../settings",
            "icons/x",
            "git_branch",
            "x.svg",
            "1password",
            "-x",
            "a b",
            "caf\u{e9}",
            "x\0",
            long.as_str(),
        ] {
            assert!(!well_formed_name(name), "{name:?}");
        }
    }
}
