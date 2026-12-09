//! The image SmithAgents builds for agents that work in a container: the
//! Dockerfile the daemon sends on the standard input of `docker build`, the
//! build's limits and the sentences a build leaves behind.
//!
//! The Dockerfile's values (the base image's digest, mise's release and its
//! checksums, the agent program's version) are raised together with the number
//! in [`super::check::BUILT_IMAGE`]. No sentence here names a path, and the
//! line an engine printed is kept only by the caller, cut to
//! [`BUILD_LINE_MAX`] characters.

use std::time::Duration;

/// The Dockerfile of the built image, read at compile time. It has no context:
/// nothing is copied in.
pub const DOCKERFILE: &str = include_str!("agent-image.Dockerfile");

/// The time a build has before its process group is killed.
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The most characters of the engine's last line of complaint a failed build
/// keeps.
pub const BUILD_LINE_MAX: usize = 300;

/// The image's sentence when a build failed and the engine said nothing about
/// why (or could not be started).
pub const BUILD_SAID_NOTHING: &str = "The image build failed, and Docker said nothing about why.";

/// The image's sentence when a build did not end in time.
pub const BUILD_NOT_IN_TIME: &str = "The image build did not end within 30 minutes.";

/// The arguments of the build: the image's name and the Dockerfile on standard
/// input (`-`).
pub fn build_args(image: &str) -> Vec<String> {
    ["build", "-t", image, "-"]
        .iter()
        .map(|a| (*a).to_owned())
        .collect()
}

/// The image's sentence after a failed build; `line` is the engine's last line
/// of complaint, as it printed it.
pub fn build_failed(line: &str) -> String {
    format!("The image build failed: {line}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::check::BUILT_IMAGE;
    use sha2::{Digest, Sha256};

    #[test]
    fn the_dockerfile_is_the_one_its_image_number_names() {
        let hex: String = Sha256::digest(DOCKERFILE.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        // A changed Dockerfile raises the number in BUILT_IMAGE, and this pair with it.
        assert_eq!(
            (BUILT_IMAGE, hex.as_str()),
            (
                "smithagents-agent:1",
                "5376000b3b0753167c16747f7cc5fa70a6b56109e54137264c5a6e82d6257bed"
            )
        );
    }

    #[test]
    fn the_dockerfile_holds_what_the_image_needs() {
        for needed in [
            "FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0",
            "sum=144e9d71401f86e975375a1b466e8ee419f2e0c3f7a5d5d217e436545e1cc624",
            "sum=6a229559d0f862ab0d336bea6878fe969b4833c3ee334506fb1c9b20c65365c6",
            "/download/v2026.12.5/mise-v2026.12.5-linux-$target",
            "claude@2.1.337",
            "git",
            "ca-certificates",
            "dpkg --print-architecture",
            "sha256sum -c -",
            "MISE_DATA_DIR=/opt/mise",
            "claude@",
            "DISABLE_AUTOUPDATER=1",
            "/usr/local/bin/claude",
            "--uid 1000",
            "--home-dir /home/agent",
            "mkdir /work",
            "chown 1000:1000 /work /home/agent",
            "USER agent",
            "WORKDIR /work",
        ] {
            assert!(DOCKERFILE.contains(needed), "{needed}");
        }
        // An empty context: nothing is copied in.
        assert!(DOCKERFILE
            .lines()
            .all(|l| !l.starts_with("COPY") && !l.starts_with("ADD")));
    }

    #[test]
    fn the_build_s_arguments_and_sentences() {
        assert_eq!(
            build_args("smithagents-agent:1"),
            ["build", "-t", "smithagents-agent:1", "-"]
        );
        assert_eq!(
            build_failed("E: no space"),
            "The image build failed: E: no space"
        );
    }
}
