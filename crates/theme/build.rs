//! Validates and embeds every `design/tokens/themes/*.json` file into the crate.

#[path = "src/color.rs"]
#[allow(dead_code)]
mod color;
#[path = "src/tokens.rs"]
#[allow(dead_code)]
mod tokens;
#[path = "src/validate.rs"]
#[allow(dead_code)]
mod validate;

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

fn fail(msg: impl std::fmt::Display) -> ! {
    println!("cargo:error={msg}");
    std::process::exit(1);
}

fn main() {
    let manifest = match env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(e) => fail(format!("CARGO_MANIFEST_DIR is not set: {e}")),
    };
    let tokens_dir = manifest.join("../../design/tokens");
    let themes_dir = tokens_dir.join("themes");
    println!("cargo:rerun-if-changed={}", tokens_dir.display());
    println!("cargo:rerun-if-changed={}", themes_dir.display());

    let base_path = tokens_dir.join("base.json");
    let palette_path = tokens_dir.join("agent-palette.json");
    println!("cargo:rerun-if-changed={}", base_path.display());
    println!("cargo:rerun-if-changed={}", palette_path.display());

    let set = match tokens::ThemeSet::load_dir(&tokens_dir) {
        Ok(set) => set,
        Err(e) => fail(format!("design tokens failed to load: {e}")),
    };
    if let Err(errs) = validate::validate(&set) {
        for err in &errs {
            println!("cargo:error=design token validation failed: {err}");
        }
        std::process::exit(1);
    }

    let mut files: Vec<PathBuf> = match fs::read_dir(&themes_dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect(),
        Err(e) => fail(format!("cannot read {}: {e}", themes_dir.display())),
    };
    files.sort_by_key(|p| p.file_name().map(|n| n.to_owned()));

    let mut out = String::new();
    let lit = |p: &PathBuf| match p.canonicalize() {
        Ok(canon) => format!("{canon:?}"),
        Err(e) => fail(format!("cannot canonicalize {}: {e}", p.display())),
    };
    for (name, path) in [("BASE_JSON", base_path), ("PALETTE_JSON", palette_path)] {
        let _ = writeln!(
            out,
            "pub const {name}: &str = include_str!({});",
            lit(&path)
        );
    }
    out.push_str("pub const THEME_FILES: &[(&str, &str)] = &[\n");
    for p in &files {
        println!("cargo:rerun-if-changed={}", p.display());
        let Some(file_name) = p.file_name() else {
            fail(format!("missing filename for {}", p.display()));
        };
        let name = file_name.to_string_lossy();
        let _ = writeln!(out, "    ({name:?}, include_str!({})),", lit(p));
    }
    out.push_str("];\n");
    let out_dir = match env::var("OUT_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(e) => fail(format!("OUT_DIR is not set: {e}")),
    };
    if let Err(e) = fs::write(out_dir.join("embedded_themes.rs"), out) {
        fail(format!("cannot write embedded_themes.rs: {e}"));
    }
}
