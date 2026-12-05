use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::tokens::ThemeSet;

mod embedded_files {
    include!(concat!(env!("OUT_DIR"), "/embedded_themes.rs"));
}

impl ThemeSet {
    /// The token set embedded at build time (validated at build time by `build.rs`).
    pub fn embedded() -> &'static ThemeSet {
        static SET: OnceLock<ThemeSet> = OnceLock::new();
        SET.get_or_init(|| {
            let themes = embedded_files::THEME_FILES
                .iter()
                .map(|(name, text)| (PathBuf::from(format!("themes/{name}")), (*text).to_owned()))
                .collect();
            #[allow(clippy::expect_used)]
            Self::assemble(
                (Path::new("base.json"), embedded_files::BASE_JSON),
                (
                    Path::new("agent-palette.json"),
                    embedded_files::PALETTE_JSON,
                ),
                themes,
            )
            .expect("embedded design tokens were validated at build time")
        })
    }
}
