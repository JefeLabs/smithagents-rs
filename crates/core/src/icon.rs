//! Icon metadata shared across the wire: size limits and content hashing.
//! SVG content validation (`check_svg` / `IconError`) lives in `smithagents-plugin-host`.

use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

/// The largest icon file.
pub const MAX_ICON_BYTES: usize = 32 * 1024;

/// 16 hex digits that change when the bytes do: the first eight bytes of
/// their SHA-256, so the same bytes have the same version in every build
/// (`std`'s `DefaultHasher` does not promise that between Rust releases).
pub fn icon_version(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut version = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(version, "{byte:02x}");
    }
    version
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

    /// Pinned: the same bytes have the same version whichever Rust release
    /// built the daemon (the start of their SHA-256).
    #[test]
    fn icon_version_is_fixed_for_fixed_bytes() {
        assert_eq!(icon_version(b"<svg/>"), "d4dc56669143034f");
        assert_eq!(icon_version(b""), "e3b0c44298fc1c14");
    }
}
