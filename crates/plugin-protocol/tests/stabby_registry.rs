//! What clippy cannot refuse: turning a reference into one of stabby's dyn
//! types. Like every conversion, it looks up (and the first one adds) the
//! type's vtable in stabby's process-wide registry, which two threads must not
//! use at once (see `one_conversion_at_a_time` in `src/dylib.rs`).
//! `clippy.toml` refuses the constructors of stabby's `Box` and `Arc` and the
//! downcasts, but a call of `from` or `into` resolves to the trait's method
//! whatever the types, so clippy cannot tell `DynRef::from` from any other.
//! This test refuses what such a conversion produces instead: a `DynRef`, or
//! a `dynptr!` of a reference, named in code anywhere in the Cargo workspace.

use std::path::{Path, PathBuf};

/// The folders that hold the Cargo workspace's members.
const MEMBER_FOLDERS: [&str; 3] = ["crates", "plugins", "tools"];

/// What names a stabby dyn type made from a reference, once a line's
/// whitespace is taken out.
const REFUSED: [&str; 2] = ["DynRef", "dynptr!(&"];

#[test]
fn no_source_names_a_stabby_dyn_type_made_from_a_reference() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    let this_test = manifest.join("tests").join("stabby_registry.rs");
    let root = manifest.parent().and_then(Path::parent).unwrap();
    let mut sources = Vec::new();
    for folder in MEMBER_FOLDERS {
        rust_sources(&root.join(folder), &mut sources);
    }
    assert!(
        sources.contains(&manifest.join("src").join("dylib.rs")),
        "the sources were not found under {}",
        root.display()
    );

    let mut found = Vec::new();
    for source in sources.iter().filter(|s| **s != this_test) {
        let text = std::fs::read_to_string(source).unwrap();
        for (n, line) in text.lines().enumerate() {
            if is_refused(line) {
                found.push(format!("{}:{}: {}", source.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "a stabby dyn type made from a reference reaches stabby's vtable \
         registry without its lock (see `one_conversion_at_a_time` in \
         crates/plugin-protocol/src/dylib.rs):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_scan_sees_each_way_of_writing_one_and_skips_comments() {
    for line in [
        "let r: stabby::DynRef<'_, VtDylibHost> = (&host).into();",
        "type Borrowed<'a> = stabby::dynptr!(&'a dyn DylibHost);",
        "type Lent<'a> = dynptr! ( & 'a mut dyn DylibHost );",
    ] {
        assert!(is_refused(line), "{line}");
    }
    for line in [
        "/// `DynRef::from` reaches the registry too.",
        "    // a `dynptr!(&T)` as well",
        "pub type BoxedDylibHost = stabby::dynptr!(stabby::boxed::Box<dyn DylibHost>);",
    ] {
        assert!(!is_refused(line), "{line}");
    }
}

/// Whether `line` is code that names a stabby dyn type made from a reference.
fn is_refused(line: &str) -> bool {
    if line.trim_start().starts_with("//") {
        return false;
    }
    let code: String = line.split_whitespace().collect();
    REFUSED.iter().any(|refused| code.contains(refused))
}

/// Every `.rs` file under `folder`, build output and hidden folders left out.
fn rust_sources(folder: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_sources(&path, into);
            }
        } else if name.ends_with(".rs") {
            into.push(path);
        }
    }
}
