//! A plugin whose host is `command` is found in the built-in plugins folder
//! with no entry file (its manifest is what is checked and re-checked), and
//! one installed from elsewhere is refused with its reason. No library is
//! opened and no daemon runs: discovery and `load_runtime` only.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use smithagents_plugin_host::LoadError;
use smithagents_plugin_protocol::HostMode;
use smithagents_server::plugins::{discover, load_runtime, Origin};

/// The plugin `efforts`: its one command `work` and its resource `effort`.
const EFFORTS: &str = r#"id = "efforts"
name = "Efforts"
version = "0.1.0"
contract = 1
host = "command"
{extra}
[[commands]]
name = "work"
label = "Work"
min_version = "0.5.0"
install = { mise = "work" }

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"]]
"#;

/// A code plugin whose resource has a command binding.
const CODE_WITH_BINDING: &str = r#"id = "efforts"
name = "Efforts"
version = "0.1.0"
contract = 1
host = "wasm"
entry = "p.wasm"

[[commands]]
name = "work"
label = "Work"
min_version = "0.5.0"
install = { mise = "work" }

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "effort"]
"#;

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A plugins root `name` under `tmp` holding the plugin `efforts` with the
/// manifest `text`, and a dummy `p.wasm` beside it: the root and the folder
/// `0755`, the files `0644`, each set here.
fn root_with(tmp: &Path, name: &str, text: &str) -> (PathBuf, PathBuf) {
    let root = tmp.join(name);
    let dir = root.join("efforts");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("plugin.toml"), text).unwrap();
    fs::write(dir.join("p.wasm"), b"x").unwrap();
    chmod(&dir.join("plugin.toml"), 0o644);
    chmod(&dir.join("p.wasm"), 0o644);
    chmod(&dir, 0o755);
    chmod(&root, 0o755);
    (root, dir)
}

/// The manifest of the command plugin with `extra` top-level lines.
fn efforts(extra: &str) -> String {
    EFFORTS.replace("{extra}", extra)
}

/// An empty plugins root `name` under `tmp`.
fn empty_root(tmp: &Path, name: &str) -> PathBuf {
    let root = tmp.join(name);
    fs::create_dir_all(&root).unwrap();
    chmod(&root, 0o755);
    root
}

/// Why the one plugin of the built-in root `builtin` was refused.
fn reason(builtin: &Path, installed: &Path) -> String {
    let (found, rejected) = discover(Some(builtin), installed);
    assert!(found.is_empty(), "found: {found:?}");
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    rejected.into_iter().next().unwrap().reason
}

#[tokio::test]
async fn a_command_plugin_in_the_built_in_folder_is_found_with_no_entry_and_loads() {
    let tmp = tempfile::tempdir().unwrap();
    let (builtin, dir) = root_with(tmp.path(), "builtin", &efforts(""));
    let installed = empty_root(tmp.path(), "installed");
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(found.len(), 1);
    let found = &found[0];
    assert_eq!(found.origin(), Origin::Builtin);
    assert_eq!(
        found.entry_path(),
        fs::canonicalize(dir.join("plugin.toml")).unwrap()
    );
    let runtime = load_runtime(found, None).await.unwrap();
    assert_eq!(runtime.mode(), HostMode::Command);
}

#[tokio::test]
async fn the_manifest_replaced_after_discovery_is_not_loaded() {
    let tmp = tempfile::tempdir().unwrap();
    let (builtin, dir) = root_with(tmp.path(), "builtin", &efforts(""));
    let installed = empty_root(tmp.path(), "installed");
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(rejected.is_empty(), "{rejected:?}");
    // Another file renamed over the manifest: a new file under the name.
    let other = dir.join("plugin.toml.new");
    fs::write(&other, efforts("")).unwrap();
    chmod(&other, 0o644);
    fs::rename(&other, dir.join("plugin.toml")).unwrap();
    let loaded = load_runtime(&found[0], None).await;
    assert!(
        matches!(&loaded, Err(LoadError::Refused { message })
            if message == "the plugin changed on disk since it was discovered"),
        "{:?}",
        loaded.err()
    );
}

#[tokio::test]
async fn an_installed_plugin_that_declares_a_command_host_is_refused_with_its_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = empty_root(tmp.path(), "builtin");
    let (installed, dir) = root_with(tmp.path(), "installed", &efforts(""));
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    assert_eq!(rejected[0].dir, dir);
    assert_eq!(
        rejected[0].reason,
        "an installed plugin cannot be fulfilled by commands"
    );
}

#[tokio::test]
async fn a_code_plugin_with_a_resource_command_is_refused_whoever_ships_it() {
    let tmp = tempfile::tempdir().unwrap();
    let empty = empty_root(tmp.path(), "none");
    let (builtin, _) = root_with(tmp.path(), "builtin", CODE_WITH_BINDING);
    let built_in = reason(&builtin, &empty);
    assert!(
        built_in.contains("belongs to a plugin whose host is command"),
        "{built_in}"
    );
    let (installed, _) = root_with(tmp.path(), "installed", CODE_WITH_BINDING);
    let installed = reason(&empty, &installed);
    assert!(
        installed.contains("belongs to a plugin whose host is command"),
        "{installed}"
    );
}

#[tokio::test]
async fn a_command_plugin_with_an_entry_or_hosts_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let none = empty_root(tmp.path(), "none");
    let (with_entry, _) = root_with(tmp.path(), "with-entry", &efforts("entry = \"p.wasm\"\n"));
    let said = reason(&with_entry, &none);
    assert!(
        said.contains("a plugin whose host is command has no entry file"),
        "{said}"
    );
    let (with_hosts, _) = root_with(
        tmp.path(),
        "with-hosts",
        &efforts("hosts = [\"api.example.com\"]\n"),
    );
    let said = reason(&with_hosts, &none);
    assert!(
        said.contains("makes no HTTP requests, so it declares no hosts"),
        "{said}"
    );
}

#[tokio::test]
async fn a_manifest_others_can_write_is_not_trusted_and_a_forged_origin_loads_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let none = empty_root(tmp.path(), "none");
    let (builtin, dir) = root_with(tmp.path(), "builtin", &efforts(""));
    chmod(&dir.join("plugin.toml"), 0o664);
    assert_eq!(
        reason(&builtin, &none),
        "plugin.toml is writable by other users"
    );
    chmod(&dir.join("plugin.toml"), 0o644);
    // A copy that claims another origin is not loaded.
    let (found, rejected) = discover(Some(&builtin), &none);
    assert!(rejected.is_empty(), "{rejected:?}");
    let forged = found[0].forged_origin_for_test(Origin::Installed);
    let loaded = load_runtime(&forged, None).await;
    assert!(
        matches!(&loaded, Err(LoadError::Refused { message })
            if message == "an installed plugin cannot be fulfilled by commands"),
        "{:?}",
        loaded.err()
    );
}
