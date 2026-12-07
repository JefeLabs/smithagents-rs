//! Which plugin directories may load, and that loading builds the right runtime.

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use smithagents_plugin_host::{icon_version, MAX_ICON_BYTES};
use smithagents_plugin_host::{LoadError, WasmEngine};
use smithagents_plugin_protocol::HostMode;
use smithagents_plugins_tool::pack_fixtures_once;
use smithagents_server::plugins::{
    discover, load_backend, Origin, PluginBackend, FEEDBACK_PLUGIN_ID,
};

/// Sets the mode; off Unix there are no modes, so this does nothing.
fn chmod(path: &Path, mode: u32) {
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    #[cfg(not(unix))]
    let _ = (path, mode);
}

/// Copies a packed fixture to `root/<id>`, rewriting its id, with explicit modes.
fn install_fixture(root: &Path, fixture: &str, id: &str) -> PathBuf {
    let src = pack_fixtures_once().dir.join(fixture);
    let dst = root.join(id);
    fs::create_dir_all(&dst).unwrap();
    chmod(root, 0o755);
    for entry in fs::read_dir(&src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_name() == "plugin.toml" {
            let text = fs::read_to_string(entry.path()).unwrap();
            let text = text.replacen(&format!("id = \"{fixture}\""), &format!("id = \"{id}\""), 1);
            fs::write(&to, text).unwrap();
        } else {
            fs::copy(entry.path(), &to).unwrap();
        }
        chmod(&to, 0o644);
    }
    chmod(&dst, 0o755);
    dst
}

/// A minimal wasm-mode plugin directory with a dummy entry (never loaded).
fn plain_plugin(root: &Path, id: &str, extra: &str) -> PathBuf {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    chmod(root, 0o755);
    fs::write(
        dir.join("plugin.toml"),
        format!(
            "id = \"{id}\"\nname = \"X\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"wasm\"\nentry = \"p.wasm\"\n{extra}"
        ),
    )
    .unwrap();
    fs::write(dir.join("p.wasm"), b"x").unwrap();
    chmod(&dir.join("p.wasm"), 0o644);
    chmod(&dir.join("plugin.toml"), 0o644);
    chmod(&dir, 0o755);
    dir
}

fn reason_for(root: &Path, dir: &Path) -> String {
    let (found, rejected) = discover(None, root);
    assert!(found.is_empty(), "unexpected plugins: {found:?}");
    rejected
        .into_iter()
        .find(|r| r.dir == dir)
        .unwrap_or_else(|| panic!("{dir:?} was not rejected"))
        .reason
}

#[test]
fn missing_and_empty_directories_yield_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (found, rejected) = discover(Some(&tmp.path().join("nope")), &tmp.path().join("nada"));
    assert!(found.is_empty() && rejected.is_empty());
    let (builtin, installed) = (tmp.path().join("b"), tmp.path().join("i"));
    fs::create_dir(&builtin).unwrap();
    fs::create_dir(&installed).unwrap();
    chmod(&builtin, 0o755);
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(found.is_empty() && rejected.is_empty());
}

#[tokio::test]
async fn builtin_and_installed_wasm_are_discovered_and_load() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = tmp.path().join("builtin");
    let installed = tmp.path().join("installed");
    install_fixture(&builtin, "github", "github");
    install_fixture(&installed, "fixture-wasm", "fixture-wasm");
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(rejected.is_empty(), "{rejected:?}");
    let ids: Vec<_> = found
        .iter()
        .map(|d| d.manifest().id().to_string())
        .collect();
    assert_eq!(ids, ["fixture-wasm", "github"]);
    assert_eq!(found[0].origin(), Origin::Installed);
    assert_eq!(found[1].origin(), Origin::Builtin);

    let engine = WasmEngine::new(None).unwrap();
    for d in &found {
        let backend = load_backend(d, Some(&engine)).await.unwrap();
        let PluginBackend::Code(rt) = backend else {
            panic!("expected Code backend");
        };
        assert_eq!(rt.mode(), HostMode::Wasm);
    }
}

#[test]
fn legacy_dylib_and_process_hosts_are_rejected_without_blocking_other_plugins() {
    let tmp = tempfile::tempdir().unwrap();
    let dylib_dir = plain_plugin(tmp.path(), "old-dylib", "");
    let text = fs::read_to_string(dylib_dir.join("plugin.toml")).unwrap();
    fs::write(
        dylib_dir.join("plugin.toml"),
        text.replace("host = \"wasm\"", "host = \"dylib\""),
    )
    .unwrap();

    let process_dir = plain_plugin(tmp.path(), "old-process", "");
    let text = fs::read_to_string(process_dir.join("plugin.toml")).unwrap();
    fs::write(
        process_dir.join("plugin.toml"),
        text.replace("host = \"wasm\"", "host = \"process\""),
    )
    .unwrap();

    plain_plugin(tmp.path(), "healthy-wasm", "");

    let (found, rejected) = discover(None, tmp.path());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].manifest().id().as_ref(), "healthy-wasm");
    let by_dir = |d: &Path| rejected.iter().find(|r| r.dir == d).unwrap().reason.clone();
    assert_eq!(
        by_dir(&dylib_dir),
        "plugin.toml is not valid: native dylib plugins are not supported"
    );
    assert_eq!(
        by_dir(&process_dir),
        "plugin.toml is not valid: this host mode is not supported"
    );
}

#[test]
fn in_process_on_disk_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p-one");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("plugin.toml"),
        "id = \"p-one\"\nname = \"X\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n",
    )
    .unwrap();
    chmod(&dir.join("plugin.toml"), 0o644);
    chmod(&dir, 0o755);
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "host mode in-process is not supported yet"
    );
}

#[test]
fn directory_name_must_equal_the_id() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "right-name", "");
    let moved = tmp.path().join("wrong-name");
    fs::rename(&dir, &moved).unwrap();
    assert_eq!(
        reason_for(tmp.path(), &moved),
        "the directory name does not match the plugin id right-name"
    );
}

#[test]
fn contract_must_be_supported() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "future", "");
    let text = fs::read_to_string(dir.join("plugin.toml")).unwrap();
    fs::write(
        dir.join("plugin.toml"),
        text.replace("contract = 1", "contract = 99"),
    )
    .unwrap();
    let reason = reason_for(tmp.path(), &dir);
    assert!(reason.contains("unsupported contract 99"), "{reason}");
}

#[test]
fn invalid_manifest_rejects_only_its_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join("bad-one");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("plugin.toml"), "not toml [").unwrap();
    chmod(&bad.join("plugin.toml"), 0o644);
    chmod(&bad, 0o755);
    let noman = tmp.path().join("no-manifest");
    fs::create_dir(&noman).unwrap();
    chmod(&noman, 0o755);
    plain_plugin(tmp.path(), "good-one", "");
    let (found, rejected) = discover(None, tmp.path());
    assert_eq!(found.len(), 1);
    assert_eq!(rejected.len(), 2);
    let by_dir = |d: &Path| rejected.iter().find(|r| r.dir == d).unwrap().reason.clone();
    assert_eq!(
        by_dir(&bad),
        "plugin.toml is not valid TOML for a plugin manifest (line 1)"
    );
    assert_eq!(by_dir(&noman), "plugin.toml cannot be read");
}

/// A plugin compiled into the daemon keeps its id from a directory in either
/// folder, which is refused before its runtime could be loaded.
#[test]
fn an_id_compiled_into_the_daemon_is_refused_in_both_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let (builtin, installed) = (tmp.path().join("b"), tmp.path().join("i"));
    let empty = tmp.path().join("none");
    // Real, loadable plugins under the reserved name.
    let in_builtin = install_fixture(&builtin, "fixture-wasm", FEEDBACK_PLUGIN_ID);
    let in_installed = install_fixture(&installed, "fixture-wasm", FEEDBACK_PLUGIN_ID);

    for (builtin, installed, dir) in [
        (Some(builtin.as_path()), empty.as_path(), &in_builtin),
        (None, installed.as_path(), &in_installed),
    ] {
        let (found, rejected) = discover(builtin, installed);
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(rejected.len(), 1, "{rejected:?}");
        assert_eq!(&rejected[0].dir, dir);
        assert_eq!(rejected[0].reason, "a built-in plugin has this id");
    }

    // Other ids in the same folders still load.
    install_fixture(&builtin, "github", "github");
    install_fixture(&installed, "fixture-wasm", "fixture-wasm");
    let (found, _) = discover(Some(&builtin), &installed);
    let ids: Vec<&str> = found.iter().map(|d| d.manifest().id().as_ref()).collect();
    assert_eq!(ids, ["fixture-wasm", "github"]);
}

#[test]
fn builtin_id_wins_over_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = tmp.path().join("b");
    let installed = tmp.path().join("i");
    plain_plugin(&builtin, "same-id", "");
    let dup = plain_plugin(&installed, "same-id", "");
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].origin(), Origin::Builtin);
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].dir, dup);
    assert_eq!(rejected[0].reason, "a built-in plugin has this id");
}

#[cfg(unix)]
#[test]
fn entry_must_exist_be_a_file_and_stay_inside() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "no-entry", "");
    fs::remove_file(dir.join("p.wasm")).unwrap();
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "the entry file does not exist"
    );

    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "dir-entry", "");
    fs::remove_file(dir.join("p.wasm")).unwrap();
    fs::create_dir(dir.join("p.wasm")).unwrap();
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "the entry file is not a regular file"
    );

    // A symlink pointing out of the plugin directory.
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.wasm");
    fs::write(&outside, b"x").unwrap();
    chmod(&outside, 0o644);
    let root = tmp.path().join("root");
    let dir = plain_plugin(&root, "escape", "");
    fs::remove_file(dir.join("p.wasm")).unwrap();
    symlink(&outside, dir.join("p.wasm")).unwrap();
    assert_eq!(
        reason_for(&root, &dir),
        "the entry file is outside the plugin directory"
    );

    // A symlink that stays inside is fine.
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "inside", "");
    fs::write(dir.join("real.bin"), b"x").unwrap();
    chmod(&dir.join("real.bin"), 0o644);
    fs::remove_file(dir.join("p.wasm")).unwrap();
    symlink("real.bin", dir.join("p.wasm")).unwrap();
    let (found, rejected) = discover(None, tmp.path());
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(found.len(), 1);
}

#[cfg(unix)]
#[test]
fn entry_writable_by_others_is_rejected() {
    for mode in [0o664, 0o646] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plain_plugin(tmp.path(), "loose-entry", "");
        chmod(&dir.join("p.wasm"), mode);
        assert_eq!(
            reason_for(tmp.path(), &dir),
            "the entry file is writable by other users"
        );
    }
}

#[cfg(unix)]
#[test]
fn plugin_directory_writable_by_others_is_rejected() {
    for mode in [0o775, 0o757] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plain_plugin(tmp.path(), "loose-dir", "");
        chmod(&dir, mode);
        assert_eq!(
            reason_for(tmp.path(), &dir),
            "the plugin directory is writable by other users"
        );
    }
}

#[cfg(unix)]
#[test]
fn plugin_directory_symlink_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("elsewhere");
    plain_plugin(&real, "linked", "");
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    let link = root.join("linked");
    symlink(real.join("linked"), &link).unwrap();
    assert_eq!(
        reason_for(&root, &link),
        "the plugin directory is a symbolic link"
    );
}

#[cfg(unix)]
#[test]
fn manifest_must_be_a_small_regular_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "linked-manifest", "");
    let real = tmp.path().join("real.toml");
    fs::rename(dir.join("plugin.toml"), &real).unwrap();
    symlink(&real, dir.join("plugin.toml")).unwrap();
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "plugin.toml is not a regular file"
    );

    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "big-manifest", "");
    let mut text = fs::read_to_string(dir.join("plugin.toml")).unwrap();
    text.push_str(&"# padding\n".repeat(30_000));
    fs::write(dir.join("plugin.toml"), text).unwrap();
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "plugin.toml is larger than 256 KiB"
    );
}

#[test]
fn results_are_sorted_by_id() {
    let tmp = tempfile::tempdir().unwrap();
    for id in ["zeta-one", "alpha-one", "mid-one"] {
        plain_plugin(tmp.path(), id, "");
    }
    let (found, _) = discover(None, tmp.path());
    let ids: Vec<_> = found
        .iter()
        .map(|d| d.manifest().id().to_string())
        .collect();
    assert_eq!(ids, ["alpha-one", "mid-one", "zeta-one"]);
}

const SECRET: &str = "DISTINCTIVE_SECRET_TEXT_123";

#[test]
fn manifest_errors_never_quote_the_file() {
    // A syntax error on a line holding the secret, and a wrong-type value.
    for (id, body) in [
        ("syntax-err", format!("name = \"{SECRET}\" oops\n")),
        ("wrong-type", format!("version = {{ x = \"{SECRET}\" }}\n")),
        ("bad-host", format!("hosts = [\"{SECRET}\"]\n")),
        ("bad-entry", format!("entry = \"{SECRET}/x\"\n")),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plain_plugin(tmp.path(), id, "");
        let text = fs::read_to_string(dir.join("plugin.toml")).unwrap();
        let text = if id == "bad-entry" {
            text.replace("entry = \"p.wasm\"\n", &body)
        } else if id == "wrong-type" {
            text.replace("version = \"0.1.0\"\n", &body)
        } else {
            format!("{text}{body}")
        };
        fs::write(dir.join("plugin.toml"), text).unwrap();
        let reason = reason_for(tmp.path(), &dir);
        assert!(!reason.contains(SECRET), "{id}: {reason}");
        assert!(!reason.contains('\n'), "{id}: {reason}");
        assert!(
            reason.starts_with("plugin.toml is not valid"),
            "{id}: {reason}"
        );
    }

    // Forward-compatible top-level unknown fields produce a note without quoting the value.
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(
        tmp.path(),
        "unknown-top",
        &format!("extra = \"{SECRET}\"\n"),
    );
    let (found, rejected) = discover(None, tmp.path());
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(found.len(), 1);
    let notes = format!("{:?}", found[0].manifest().notes());
    assert!(notes.contains("extra"), "{notes}");
    assert!(!notes.contains(SECRET), "{notes}");
    let _ = dir;
}

#[cfg(unix)]
#[test]
fn world_writable_builtin_root_rejects_the_builtin_side() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = tmp.path().join("b");
    plain_plugin(&builtin, "one-plugin", "");
    chmod(&builtin, 0o777);
    let (found, rejected) = discover(Some(&builtin), &tmp.path().join("none"));
    assert!(found.is_empty());
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].dir, builtin);
    assert_eq!(
        rejected[0].reason,
        "the built-in plugins directory is writable by other users"
    );
}

#[cfg(unix)]
#[test]
fn manifest_writable_by_others_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "loose-toml", "");
    chmod(&dir.join("plugin.toml"), 0o664);
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "plugin.toml is writable by other users"
    );
}

#[cfg(unix)]
#[test]
fn directory_between_a_symlinked_entry_and_its_target_must_be_trusted_for_both_origins() {
    for is_builtin in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("plugins");
        let dir = plain_plugin(&root, "linked-in", "");
        let sub = dir.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::rename(dir.join("p.wasm"), sub.join("real.bin")).unwrap();
        fs::remove_file(dir.join("p.wasm")).ok();
        symlink("sub/real.bin", dir.join("p.wasm")).unwrap();
        chmod(&sub, 0o777);
        let (found, rejected) = if is_builtin {
            discover(Some(&root), &tmp.path().join("none"))
        } else {
            discover(None, &root)
        };
        assert!(found.is_empty(), "builtin={is_builtin}");
        assert_eq!(
            rejected[0].reason,
            "a directory holding the entry file is writable by other users"
        );
        chmod(&sub, 0o755);
        let (found, rejected) = if is_builtin {
            discover(Some(&root), &tmp.path().join("none"))
        } else {
            discover(None, &root)
        };
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(found.len(), 1);
    }
}

#[tokio::test]
async fn a_directory_swapped_after_discovery_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    install_fixture(tmp.path(), "fixture-wasm", "fixture-wasm");
    let (found, _) = discover(None, tmp.path());
    fs::rename(
        tmp.path().join("fixture-wasm"),
        tmp.path().join("moved-away"),
    )
    .unwrap();
    install_fixture(tmp.path(), "fixture-wasm", "fixture-wasm");
    let engine = WasmEngine::new(None).unwrap();
    let err = load_backend(&found[0], Some(&engine)).await.err().unwrap();
    assert!(matches!(err, LoadError::Refused { .. }), "{err:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn an_entry_made_writable_after_discovery_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = install_fixture(tmp.path(), "fixture-wasm", "fixture-wasm");
    let (found, _) = discover(None, tmp.path());
    let entry = found[0].manifest().entry().unwrap().to_owned();
    chmod(&dir.join(entry), 0o666);
    let engine = WasmEngine::new(None).unwrap();
    let err = load_backend(&found[0], Some(&engine)).await.err().unwrap();
    assert!(matches!(err, LoadError::Refused { .. }), "{err:?}");
}

#[test]
fn overlapping_roots_skip_the_installed_side() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = tmp.path().join("b");
    plain_plugin(&builtin, "one-plugin", "");
    for installed in [
        builtin.clone(),
        builtin.join("one-plugin"),
        tmp.path().to_path_buf(),
    ] {
        let (found, rejected) = discover(Some(&builtin), &installed);
        assert_eq!(found.len(), 1, "{installed:?}");
        assert_eq!(found[0].origin(), Origin::Builtin);
        assert!(
            rejected.iter().any(|r| r.dir == installed
                && r.reason == "the installed plugins directory overlaps the built-in one"),
            "{rejected:?}"
        );
    }
}

#[test]
fn a_rejected_builtin_still_reserves_its_id() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = tmp.path().join("b");
    let installed = tmp.path().join("i");
    let broken = plain_plugin(&builtin, "taken-id", "");
    fs::write(broken.join("plugin.toml"), "garbage [").unwrap();
    let dup = plain_plugin(&installed, "taken-id", "");
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(found.is_empty());
    let r = rejected.iter().find(|r| r.dir == dup).unwrap();
    assert_eq!(r.reason, "a built-in plugin has this id");
}

#[cfg(unix)]
#[test]
fn untrusted_builtin_root_still_reserves_its_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let builtin = tmp.path().join("b");
    let installed = tmp.path().join("i");
    install_fixture(&builtin, "github", "github");
    chmod(&builtin, 0o777);
    let dup = install_fixture(&installed, "fixture-wasm", "github");
    let (found, rejected) = discover(Some(&builtin), &installed);
    assert!(found.is_empty());
    assert!(rejected.iter().any(|r| r.dir == builtin));
    let r = rejected.iter().find(|r| r.dir == dup).unwrap();
    assert_eq!(r.reason, "a built-in plugin has this id");
}

#[test]
fn each_manifest_error_has_its_own_plain_sentence() {
    let cases = [
        (
            "hosts = [\"a.example\", \"b.example\"]\n[[secrets]]\nkey = \"tok\"\nlabel = \"T\"\n",
            "plugin.toml is not valid: a secret must list its hosts when the plugin declares more than one",
        ),
        (
            "hosts = [\"a.example\"]\n[[secrets]]\nkey = \"tok\"\nlabel = \"T\"\n[[secrets]]\nkey = \"tok\"\nlabel = \"T\"\n",
            "plugin.toml is not valid: a secret key is declared twice",
        ),
        (
            "hosts = [\"not a host\"]\n",
            "plugin.toml is not valid: a host name is not valid",
        ),
        (
            "[[resources]]\nkind = \"items\"\nlabel = \"a\\u001b[2Jb\"\ninterval_secs = 60\n",
            "plugin.toml is not valid: a name, label, value or help text is empty, too long or holds hidden characters",
        ),
    ];
    for (extra, expected) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plain_plugin(tmp.path(), "bad-field", extra);
        assert_eq!(reason_for(tmp.path(), &dir), expected, "{extra}");
    }
}

#[cfg(unix)]
#[test]
fn a_symlinked_plugins_root_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    plain_plugin(&real, "one-plugin", "");
    let link = tmp.path().join("link");
    symlink(&real, &link).unwrap();
    for (builtin, installed) in [
        (None, link.clone()),
        (Some(link.clone()), tmp.path().join("none")),
    ] {
        let (found, rejected) = discover(builtin.as_deref(), &installed);
        assert!(found.is_empty());
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].dir, link);
        assert_eq!(
            rejected[0].reason,
            "the plugins directory is a symbolic link"
        );
    }
}

#[cfg(unix)]
const PLAIN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#;

/// The manifest lines of a plugin whose own icon is `icons/plugin.svg`, with
/// one resource and a tool per name in `tools`, each with the icon file
/// `icons/<name>.svg`.
#[cfg(unix)]
fn with_icons(tools: &[&str]) -> String {
    let mut extra = String::from(
        "icon = { file = \"icons/plugin.svg\" }\n\n[[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 60\n",
    );
    for tool in tools {
        extra.push_str(&format!(
            "\n[[tools]]\nid = \"{tool}\"\nlabel = \"Tool\"\nresource = \"items\"\nicon = {{ file = \"icons/{tool}.svg\" }}\n"
        ));
    }
    extra
}

/// Writes `dir/icons/<name>` with mode 0644, its folder with mode 0755.
#[cfg(unix)]
fn write_icon(dir: &Path, name: &str, text: &str) -> PathBuf {
    let icons = dir.join("icons");
    fs::create_dir_all(&icons).unwrap();
    chmod(&icons, 0o755);
    let path = icons.join(name);
    fs::write(&path, text).unwrap();
    chmod(&path, 0o644);
    path
}

#[cfg(unix)]
#[test]
fn a_good_icon_is_loaded_and_a_bad_one_is_a_note_not_a_rejection() {
    // Review Focus 5
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.svg");
    fs::write(&outside, PLAIN_SVG).unwrap();
    chmod(&outside, 0o644);
    let installed = tmp.path().join("installed");
    let dir = plain_plugin(
        &installed,
        "iconic",
        &with_icons(&["linked", "loose", "scripted"]),
    );
    write_icon(&dir, "plugin.svg", PLAIN_SVG);
    symlink(&outside, dir.join("icons").join("linked.svg")).unwrap();
    let loose = write_icon(&dir, "loose.svg", PLAIN_SVG);
    chmod(&loose, 0o646);
    write_icon(
        &dir,
        "scripted.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#,
    );

    let (found, rejected) = discover(None, &installed);

    assert!(rejected.is_empty(), "{rejected:?}");
    let d = &found[0];
    assert_eq!(d.icons().len(), 1);
    assert_eq!(d.icons()[0].tool, None);
    assert_eq!(&*d.icons()[0].bytes, PLAIN_SVG.as_bytes());
    assert_eq!(d.icons()[0].version, icon_version(PLAIN_SVG.as_bytes()));
    assert_eq!(d.notes().len(), 3);
    assert!(d.notes().iter().any(|n| n.contains("symbolic link")));
    assert!(d.notes().iter().any(|n| n.contains("script")));
    assert_eq!(
        d.notes(),
        [
            "icon for linked: it is a symbolic link",
            "icon for loose: the file is writable by other users",
            "icon for scripted: it holds a script or an event handler",
        ]
    );
}

#[cfg(unix)]
#[test]
fn an_icon_too_heavy_to_draw_is_a_note_and_the_plugin_still_loads() {
    // An arc a parser would split into some 10^11 curves, filter passes, a
    // layer: refused here, by the check alone, which only reads the XML.
    let tmp = tempfile::tempdir().unwrap();
    let installed = tmp.path().join("installed");
    let dir = plain_plugin(&installed, "iconic", &with_icons(&["arc", "blur", "layer"]));
    write_icon(&dir, "plugin.svg", PLAIN_SVG);
    write_icon(
        &dir,
        "arc.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0A1e70 1e70 0 1 1 1e70 0"/></svg>"#,
    );
    write_icon(
        &dir,
        "blur.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16" filter="blur(9) blur(9)"/></svg>"#,
    );
    write_icon(
        &dir,
        "layer.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g opacity="0.5"><path d="M4 4h16"/></g></svg>"#,
    );

    let (found, rejected) = discover(None, &installed);

    assert!(rejected.is_empty(), "{rejected:?}");
    let d = &found[0];
    assert_eq!(d.icons().len(), 1, "only the plugin's own");
    assert_eq!(d.icons()[0].tool, None);
    assert_eq!(
        d.notes(),
        [
            "icon for arc: it holds a number larger than 1,000,000",
            "icon for blur: it holds a filter attribute, and only a plain shape's attributes are allowed",
            "icon for layer: it puts opacity on a group, and only a shape may have it",
        ]
    );
}

#[cfg(unix)]
#[test]
fn an_icon_too_large_missing_or_behind_a_linked_folder_is_a_note() {
    let tmp = tempfile::tempdir().unwrap();
    let installed = tmp.path().join("installed");
    let extra = with_icons(&["big", "gone"]).replace("icons/plugin.svg", "icons/deep/plugin.svg");
    let dir = plain_plugin(&installed, "iconic", &extra);
    // The plugin's own icon is under a folder that links out of the plugin.
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    chmod(&elsewhere, 0o755);
    fs::write(elsewhere.join("plugin.svg"), PLAIN_SVG).unwrap();
    chmod(&elsewhere.join("plugin.svg"), 0o644);
    write_icon(&dir, "big.svg", &" ".repeat(MAX_ICON_BYTES + 1));
    symlink(&elsewhere, dir.join("icons").join("deep")).unwrap();

    let (found, rejected) = discover(None, &installed);

    assert!(rejected.is_empty(), "{rejected:?}");
    assert!(found[0].icons().is_empty());
    assert_eq!(
        found[0].notes(),
        [
            "icon for the plugin: a directory on its path is a symbolic link",
            "icon for big: the file is larger than 32 KiB",
            "icon for gone: the file does not exist",
        ]
    );
}

#[cfg(unix)]
#[test]
fn an_icon_in_a_folder_others_can_write_is_a_note() {
    let tmp = tempfile::tempdir().unwrap();
    let installed = tmp.path().join("installed");
    let dir = plain_plugin(&installed, "iconic", &with_icons(&["inner"]));
    write_icon(&dir, "plugin.svg", PLAIN_SVG);
    write_icon(&dir, "inner.svg", PLAIN_SVG);
    for mode in [0o777, 0o775, 0o757] {
        chmod(&dir.join("icons"), mode);

        let (found, rejected) = discover(None, &installed);

        assert!(rejected.is_empty(), "{rejected:?}");
        assert!(found[0].icons().is_empty(), "{mode:o}");
        assert_eq!(
            found[0].notes(),
            [
                "icon for the plugin: a directory holding the icon is writable by other users",
                "icon for inner: a directory holding the icon is writable by other users",
            ]
        );
    }
    chmod(&dir.join("icons"), 0o755);
    let (found, _) = discover(None, &installed);
    assert_eq!(found[0].icons().len(), 2);
    assert!(found[0].notes().is_empty(), "{:?}", found[0].notes());
}

#[cfg(unix)]
#[test]
fn a_symlinked_builtin_root_keeps_every_installed_plugin_out() {
    // The built-in ids behind the link are never read, so none is reserved:
    // an installed plugin could take one. None loads.
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    plain_plugin(&real, "taken-id", "");
    let link = tmp.path().join("link");
    symlink(&real, &link).unwrap();
    let installed = tmp.path().join("i");
    plain_plugin(&installed, "taken-id", "");
    plain_plugin(&installed, "other-one", "");

    let (found, rejected) = discover(Some(&link), &installed);
    assert!(found.is_empty(), "{found:?}");
    let reasons: Vec<_> = rejected
        .iter()
        .map(|r| (r.dir.clone(), r.reason.as_str()))
        .collect();
    assert_eq!(
        reasons,
        [
            (installed.clone(), "the built-in plugins directory is a symbolic link; installed plugins are not loaded"),
            (link.clone(), "the plugins directory is a symbolic link"),
        ]
    );
}

#[test]
fn an_installed_plugin_may_not_provide_an_agent_program_and_a_built_in_one_may() {
    const ROLE: &str = "[[commands]]\nname = \"my-agent\"\nlabel = \"My agent\"\n\
                        [provides.agent]\n[provides.agent.command]\nadapter = \"codex\"\ncommand = \"my-agent\"\n";
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "my-agent", ROLE);
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built"
    );
    let builtin = tempfile::tempdir().unwrap();
    plain_plugin(builtin.path(), "my-agent", ROLE);
    let (found, rejected) = discover(Some(builtin.path()), Path::new("/nonexistent"));
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(found[0].manifest().id().as_ref(), "my-agent");
}

#[test]
fn no_plugin_folder_may_take_an_agent_provider_s_id() {
    for id in ["claude-code", "agy", "codex"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plain_plugin(tmp.path(), id, "");
        assert_eq!(
            reason_for(tmp.path(), &dir),
            "a built-in plugin has this id",
            "{id}"
        );
        let (found, rejected) = discover(Some(tmp.path()), Path::new("/nonexistent"));
        assert!(found.is_empty(), "{id}");
        assert_eq!(rejected[0].reason, "a built-in plugin has this id", "{id}");
    }
}

#[tokio::test]
async fn a_wasm_plugin_of_contract_3_acts_and_one_of_contract_1_carries_out_no_actions() {
    use std::sync::Arc;

    use serde_json::json;
    use smithagents_plugin_host::{
        CallError, CallPurpose, HostServices, HttpPolicy, StaticSecrets,
    };
    use smithagents_plugin_protocol::{ActionRequest, PluginError, NO_ACTIONS};

    // The packed fixture-wasm, whose manifest says contract 3 (the SDK's), and
    // the same component under a manifest of contract 1.
    let tmp = tempfile::tempdir().unwrap();
    let installed = tmp.path().join("installed");
    install_fixture(&installed, "fixture-wasm", "fixture-wasm");
    let older = install_fixture(&installed, "fixture-wasm", "fixture-one");
    let manifest = older.join("plugin.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    assert!(text.contains("contract = 3\n"), "{text}");
    fs::write(
        &manifest,
        text.replacen("contract = 3\n", "contract = 1\n", 1),
    )
    .unwrap();
    let (found, rejected) = discover(None, &installed);
    assert!(rejected.is_empty(), "{rejected:?}");
    let contracts: Vec<_> = found
        .iter()
        .map(|d| (d.manifest().id().to_string(), d.manifest().contract()))
        .collect();
    assert_eq!(
        contracts,
        [
            ("fixture-one".to_string(), 1),
            ("fixture-wasm".to_string(), 3)
        ]
    );

    let engine = WasmEngine::new(None).unwrap();
    let refuse = ActionRequest::new("refuse", json!({}), json!({}));
    let mut answers = Vec::new();
    for d in &found {
        let PluginBackend::Code(runtime) = load_backend(d, Some(&engine)).await.unwrap() else {
            panic!("expected code backend");
        };
        let secrets = Arc::new(StaticSecrets(Default::default()));
        let services = HostServices::new(d.manifest(), secrets, HttpPolicy::default()).unwrap();
        let call = Arc::new(services).begin_call(CallPurpose::Plan);
        answers.push(runtime.plan_action(call, refuse.clone()).await);
    }
    // Contract 1: no actions, and nothing called.
    assert_eq!(
        answers[0],
        Err(CallError::Contract {
            message: NO_ACTIONS.into()
        })
    );
    // Contract 3: the plugin's own answer.
    assert_eq!(
        answers[1],
        Err(CallError::Plugin(PluginError::Refused {
            message: "the fixture refuses".into()
        }))
    );
}

#[test]
fn an_installed_plugin_whose_action_runs_a_command_is_refused() {
    const ACTION: &str = "[[commands]]\nname = \"work\"\nlabel = \"Work\"\n\
                          [[resources]]\nkind = \"effort\"\nlabel = \"Efforts\"\ninterval_secs = 300\n\
                          [[actions]]\nid = \"finish\"\nlabel = \"Finish\"\neffect = \"local\"\n\
                          applies_to = { resource = \"effort\", scope = \"row\" }\n\
                          [actions.command]\nname = \"work\"\nargs = [\"finish\"]\n";
    let tmp = tempfile::tempdir().unwrap();
    let dir = plain_plugin(tmp.path(), "work", ACTION);
    assert_eq!(
        reason_for(tmp.path(), &dir),
        "an installed plugin's action cannot be fulfilled by a command"
    );
    // A built-in one is found.
    let builtin = tempfile::tempdir().unwrap();
    plain_plugin(builtin.path(), "work", ACTION);
    let (found, rejected) = discover(Some(builtin.path()), Path::new("/nonexistent"));
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(found[0].manifest().id().as_ref(), "work");
}
