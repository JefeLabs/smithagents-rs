//! Validates `design/tokens/agent-palette.json` at compile time and emits
//! typed constants into `OUT_DIR/embedded_palette.rs`.

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Deserialize)]
struct Tokens {
    reserved_hue_ranges: BTreeMap<String, (f32, f32)>,
    colors: Vec<Color>,
}

#[derive(Deserialize)]
struct Color {
    l: f32,
    c: f32,
    h: f32,
}

fn in_range(h: f32, (start, end): (f32, f32)) -> bool {
    let h = h.rem_euclid(360.0);
    if start > end {
        h >= start || h <= end
    } else {
        h >= start && h <= end
    }
}

fn fail(msg: impl std::fmt::Display) -> ! {
    println!("cargo:error={msg}");
    std::process::exit(1);
}

fn main() {
    let manifest = match env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(e) => fail(format!("CARGO_MANIFEST_DIR is not set: {e}")),
    };
    let path = manifest.join("../../design/tokens/agent-palette.json");
    println!("cargo:rerun-if-changed={}", path.display());

    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => fail(format!("cannot read {}: {e}", path.display())),
    };
    let tokens: Tokens = match serde_json::from_str(&text) {
        Ok(t) => t,
        Err(e) => fail(format!("invalid {}: {e}", path.display())),
    };
    if tokens.colors.is_empty() {
        fail("agent-palette.json must define at least one color");
    }
    if tokens.reserved_hue_ranges.is_empty() {
        fail("agent-palette.json must define reserved_hue_ranges");
    }
    for (name, (start, end)) in &tokens.reserved_hue_ranges {
        if !start.is_finite() || !end.is_finite() {
            fail(format!("reserved hue range `{name}` has non-finite bounds"));
        }
    }
    for (idx, color) in tokens.colors.iter().enumerate() {
        if !color.l.is_finite() || !color.c.is_finite() || !color.h.is_finite() {
            fail(format!(
                "agent-palette.json color[{idx}] has non-finite values"
            ));
        }
        for (name, range) in &tokens.reserved_hue_ranges {
            if in_range(color.h, *range) {
                fail(format!(
                    "agent-palette.json color[{idx}] hue {} falls in reserved range `{name}` ({:?})",
                    color.h, range
                ));
            }
        }
    }

    let mut out = String::from("pub const PALETTE: &[AgentColor] = &[\n");
    for c in &tokens.colors {
        let _ = writeln!(
            out,
            "    AgentColor {{ l: {:?}_f32, c: {:?}_f32, h: {:?}_f32 }},",
            c.l, c.c, c.h
        );
    }
    out.push_str("];\npub const RESERVED_HUE_RANGES: &[(f32, f32)] = &[\n");
    for (start, end) in tokens.reserved_hue_ranges.values() {
        let _ = writeln!(out, "    ({:?}_f32, {:?}_f32),", start, end);
    }
    out.push_str("];\n");

    let out_dir = match env::var("OUT_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(e) => fail(format!("OUT_DIR is not set: {e}")),
    };
    if let Err(e) = fs::write(out_dir.join("embedded_palette.rs"), out) {
        fail(format!("cannot write embedded_palette.rs: {e}"));
    }

    let wire_schema_path = manifest.join("wire-schema.json");
    println!("cargo:rerun-if-changed={}", wire_schema_path.display());
    let schema_bytes = match fs::read(&wire_schema_path) {
        Ok(bytes) => bytes,
        Err(e) => fail(format!("cannot read {}: {e}", wire_schema_path.display())),
    };
    let digest = <sha2::Sha256 as sha2::Digest>::digest(&schema_bytes);
    let mut hash = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(hash, "{byte:02x}");
    }
    let hash_rs = format!("pub const WIRE_SCHEMA_HASH: &str = {hash:?};\n");
    if let Err(e) = fs::write(out_dir.join("wire_schema_hash.rs"), hash_rs) {
        fail(format!("cannot write wire_schema_hash.rs: {e}"));
    }
}
