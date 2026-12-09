//! A sandbox provider's manifest and adapter words, for the tests that start a
//! plugin manager over one. No tool is found or run through them.

use std::path::{Path, PathBuf};

use smithagents_core::agent::AgentProgram;
use smithagents_core::sandbox::SandboxKind;
use smithagents_server::sandbox::AdapterWords;

/// A canary `name` in `dir`: a script written by
/// `smithagents_test_support::shell_script` whose body writes a file `ran`
/// beside it. A test ends asserting `ran` is absent.
pub fn canary(dir: &Path, name: &str) -> PathBuf {
    smithagents_test_support::shell_script(&dir.join(name), "touch \"$(dirname \"$0\")/ran\"")
}

/// The whole test manifest of a Strands Box provider: `id = "strands-box"`,
/// `contract = 1`, `host = "in-process"`, one `[[commands]]` `box`
/// (`min_version = "0.3.3"`, `install_url`), then its `[provides.isolation]`
/// (a copy of `crates/plugin-protocol/tests/isolation.rs`' `manifest(STRANDS_BOX)`).
pub const STRANDS_BOX_MANIFEST: &str = r#"
id = "strands-box"
name = "Strands Box"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "box"
label = "Strands Box"
min_version = "0.3.3"
install_url = "https://example.com/box"

[provides.isolation]
guards = ["folder", "worktree"]
wraps = ["claude_code"]
worktree_work = "in_place"
records = ["commands", "command_files", "network_requests", "mcp_calls"]
secrets = "injected"

[provides.isolation.command]
adapter = "strands_box"
command = "box"
fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }
"#;

/// The whole manifest of the Docker Sandboxes provider, as the daemon embeds
/// it: `id = "docker-sandboxes"`, one `[[commands]]` `sbx`, then its
/// `[provides.isolation]`, whose worktree agents work in the tool's own copy
/// (`worktree_work = "own_copy"`) and whose record is its hosts, counted.
pub const DOCKER_SANDBOXES_MANIFEST: &str = r#"
id = "docker-sandboxes"
name = "Docker Sandboxes"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "sbx"
label = "Docker Sandboxes"
min_version = "0.55.0"
install_url = "https://docs.docker.com/ai/sandboxes/install/"

[provides.isolation]
guards = ["folder", "worktree"]
wraps = ["claude_code"]
worktree_work = "own_copy"
records = ["network_hosts"]
secrets = "injected"

[provides.isolation.command]
adapter = "docker_sandboxes"
command = "sbx"
fixed_env = { SBX_NO_TELEMETRY = "1" }
"#;

/// Strands Box's adapter words: its kind, wrapping Claude Code.
pub fn box_words() -> AdapterWords {
    AdapterWords {
        kind: SandboxKind::StrandsBox,
        wraps: vec![AgentProgram::ClaudeCode],
    }
}
