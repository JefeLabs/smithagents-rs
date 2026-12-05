//! Icon metadata shared across the wire: size limits and content hashing.
//! SVG content validation (`check_svg` / `IconError`) lives in `smithagents-plugin-host`.

use std::hash::{DefaultHasher, Hasher};

/// The largest icon file.
pub const MAX_ICON_BYTES: usize = 32 * 1024;

/// 16 hex digits that change when the bytes do.
pub fn icon_version(bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_version_is_16_hex_digits_and_tracks_bytes() {
        let a = icon_version(b"<svg/>");
        let b = icon_version(b"<svg></svg>");
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert_eq!(a, icon_version(b"<svg/>"));
        assert_eq!(MAX_ICON_BYTES, 32 * 1024);
    }
}
