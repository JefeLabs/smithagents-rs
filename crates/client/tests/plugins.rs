//! Plugins through the client, against the real `smithagentsd`: a packed
//! WebAssembly fixture installed in the home's `plugins/` directory is listed,
//! enabled, synced and read back, with what it declares: a tool, icon files
//! and a typed field.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;
use smithagents_client::{ensure_daemon_with, ClientError, PluginItemsParams, SpawnOptions};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::plugin::{IconRef, PluginState, ValuesPage};
use smithagents_core::VERSION;
use smithagents_plugins_tool::pack_fixtures_once;

use common::{daemon_bin, TestHome};

const PATIENCE: Duration = Duration::from_secs(60);
const SECRET: &str = "s3cr3t-value-for-the-client-test";
const ENTRY: &str = "smithagents_plugin_fixture_wasm.wasm";
/// The plugin's own icon file and its tool's: plain shapes, which pass the
/// daemon's check.
const PLUGIN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#;
const TOOL_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#;

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Installs the packed wasm fixture with a manifest of its own: the packed one
/// declares hostile test resources the scheduler would run once enabled. Its
/// own manifest declares an icon file, a tool with an icon file of its own,
/// and a filterable field the fixture's items leave out.
fn install_plugin(home: &Path) {
    let dir = home.join("plugins").join("fixture-wasm");
    fs::create_dir_all(&dir).unwrap();
    chmod(home, 0o700);
    chmod(&home.join("plugins"), 0o755);
    let wasm = dir.join(ENTRY);
    fs::copy(
        pack_fixtures_once().dir.join("fixture-wasm").join(ENTRY),
        &wasm,
    )
    .unwrap();
    chmod(&wasm, 0o644);
    let manifest = dir.join("plugin.toml");
    fs::write(
        &manifest,
        format!(
            "id = \"fixture-wasm\"\nname = \"Fixture\"\nversion = \"0.1.0\"\ncontract = 1\n\
             host = \"wasm\"\nentry = \"{ENTRY}\"\nhosts = [\"fixture.invalid\"]\n\
             icon = {{ file = \"icons/plugin.svg\" }}\n\
             [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"fixture.invalid\"]\n\
             [[settings]]\nkey = \"note\"\nlabel = \"Note\"\nkind = \"text\"\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
             [[resources.fields]]\nkey = \"note\"\nlabel = \"Note\"\ntype = \"text\"\nfilterable = true\n\
             [[tools]]\nid = \"items\"\nlabel = \"Items\"\nresource = \"items\"\n\
             icon = {{ file = \"icons/items.svg\" }}\n"
        ),
    )
    .unwrap();
    chmod(&manifest, 0o644);
    let icons = dir.join("icons");
    fs::create_dir_all(&icons).unwrap();
    for (name, svg) in [("plugin.svg", PLUGIN_SVG), ("items.svg", TOOL_SVG)] {
        fs::write(icons.join(name), svg).unwrap();
        chmod(&icons.join(name), 0o644);
    }
    chmod(&icons, 0o755);
    chmod(&dir, 0o755);
}

async fn within<T>(what: &str, fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

#[tokio::test]
async fn a_client_lists_enables_syncs_and_reads_a_wasm_plugin() {
    let bin = daemon_bin();
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap();
    install_plugin(home.path());
    let options = SpawnOptions {
        args: vec![],
        env: vec![(
            "SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN".into(),
            SECRET.into(),
        )],
    };
    let client = within(
        "ensure_daemon_with",
        ensure_daemon_with(home.path(), bin, VERSION, &options),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", home.log()));

    // Other plugins may sit beside the daemon binary: look only at ours.
    let all = client.plugins().await.unwrap();
    let ours = all.iter().find(|p| p.id == "fixture-wasm").expect("listed");
    assert!(!ours.enabled);
    assert_eq!(ours.state, PluginState::Disabled);
    assert!(!ours.builtin);
    assert_eq!(ours.host, "wasm");
    assert_eq!(ours.resources.len(), 1);
    assert!(ours.not_honoured.is_empty(), "{:?}", ours.not_honoured);
    // Disabled: its tool is not on the rail.
    let tools = client.tools().await.unwrap();
    assert!(
        !tools.iter().any(|t| t.plugin_id == "fixture-wasm"),
        "{tools:?}"
    );

    let missing = client.plugin("no-such-plugin").await.unwrap_err();
    assert!(
        matches!(&missing, ClientError::Api { status: 404, code, .. } if code == "plugin_not_found"),
        "{missing:?}"
    );
    // An id never reaches another route: these name no plugin. Unencoded,
    // `x/../fixture-wasm` would reach the real plugin's routes.
    let not_found = |what: &str, odd: &str, err: ClientError| {
        assert!(
            matches!(&err, ClientError::Api { status: 404, .. }),
            "{what} {odd:?}: {err:?}"
        );
    };
    let empty = serde_json::json!({});
    for odd in [
        "a/b",
        "..",
        ".",
        "a?b",
        "a#b",
        "%2e%2e",
        "",
        "x/../fixture-wasm",
    ] {
        not_found("plugin", odd, client.plugin(odd).await.unwrap_err());
        let err = client
            .plugin_items("fixture-wasm", odd, &PluginItemsParams::default())
            .await
            .unwrap_err();
        not_found("items of", odd, err);
        let err = client
            .plugin_values("fixture-wasm", odd, "note")
            .await
            .unwrap_err();
        not_found("values of", odd, err);
        not_found("icon of", odd, client.plugin_icon(odd).await.unwrap_err());
        let err = client.tool_icon("fixture-wasm", odd).await.unwrap_err();
        not_found("icon of tool", odd, err);
        let err = client.set_plugin_enabled(odd, false).await.unwrap_err();
        not_found("disable", odd, err);
        not_found(
            "settings of",
            odd,
            client.plugin_settings(odd).await.unwrap_err(),
        );
        let err = client.set_plugin_settings(odd, &empty).await.unwrap_err();
        not_found("set settings of", odd, err);
        let err = client.sync_plugin_resource(odd, "items").await.unwrap_err();
        not_found("sync of plugin", odd, err);
        let err = client
            .sync_plugin_resource("fixture-wasm", odd)
            .await
            .unwrap_err();
        not_found("sync of resource", odd, err);
        let err = client.install_plugin_command(odd, "gh").await.unwrap_err();
        not_found("install for", odd, err);
    }
    // An installed plugin's commands are never installed, whatever the name (an
    // encoded `/` stays in the name); `.` and `..` reach no route.
    for name in ["gh", "a/b"] {
        let refused = client
            .install_plugin_command("fixture-wasm", name)
            .await
            .unwrap_err();
        assert!(
            matches!(&refused, ClientError::Api { status: 403, code, .. } if code == "not_allowed"),
            "{name:?}: {refused:?}"
        );
    }
    for odd in ["..", "."] {
        let err = client
            .install_plugin_command("fixture-wasm", odd)
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ClientError::Api { status: 404, .. }),
            "{odd:?}: {err:?}"
        );
    }

    let refused = client
        .sync_plugin_resource("fixture-wasm", "items")
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, ClientError::Api { status: 409, code, .. } if code == "plugin_disabled"),
        "{refused:?}"
    );

    assert_eq!(
        client.plugin_settings("fixture-wasm").await.unwrap(),
        serde_json::json!({})
    );
    client
        .set_plugin_settings("fixture-wasm", &serde_json::json!({"note": "hi"}))
        .await
        .unwrap();
    assert_eq!(
        client.plugin_settings("fixture-wasm").await.unwrap(),
        serde_json::json!({"note": "hi"})
    );

    let enabled = client
        .set_plugin_enabled("fixture-wasm", true)
        .await
        .unwrap();
    assert!(enabled.enabled);

    // Enabling starts a sync; wait for its six items.
    let deadline = Instant::now() + PATIENCE;
    loop {
        let page = client
            .plugin_items("fixture-wasm", "items", &PluginItemsParams::default())
            .await
            .unwrap();
        if page.items.len() == 6 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no six items yet: {page:?}\n{}",
            home.log()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let status = client.plugin("fixture-wasm").await.unwrap();
    assert_eq!(status.state, PluginState::Ready, "{status:?}");
    assert_eq!(status.resources[0].item_count, 6);

    // A manual sync is accepted (it may find the run already finished).
    client
        .sync_plugin_resource("fixture-wasm", "items")
        .await
        .unwrap();

    // Paging, searching, sorting and filtering through the client's
    // parameters.
    let items = |params: PluginItemsParams| {
        let client = &client;
        async move { client.plugin_items("fixture-wasm", "items", &params).await }
    };
    let first = items(PluginItemsParams {
        limit: Some(4),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap();
    assert_eq!(first.items.len(), 4);
    let rest = items(PluginItemsParams {
        limit: Some(4),
        after: first.next.clone(),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap();
    assert_eq!(rest.items.len(), 2);
    assert!(rest.next.is_none());
    let found = items(PluginItemsParams {
        q: Some("item-3".into()),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap();
    assert_eq!(found.items.len(), 1);
    let bad = items(PluginItemsParams {
        after: Some("zz".into()),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap_err();
    assert!(
        matches!(&bad, ClientError::Api { status: 400, code, .. } if code == "bad_cursor"),
        "{bad:?}"
    );
    let sorted = items(PluginItemsParams {
        sort: Some("title:desc".into()),
        limit: Some(1),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap();
    assert_eq!(sorted.items[0].id, "item-6");
    // No item gives the field: none matches a filter on it.
    let filtered = items(PluginItemsParams {
        filter: Some(json!({"note": {"contains": "a & b?"}})),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap();
    assert!(filtered.items.is_empty(), "{filtered:?}");
    let refused = items(PluginItemsParams {
        sort: Some("note".into()),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap_err();
    assert!(
        matches!(&refused, ClientError::Api { status: 400, code, .. } if code == "invalid_sort"),
        "{refused:?}"
    );
    let refused = items(PluginItemsParams {
        parent: Some("item-1".into()),
        ..PluginItemsParams::default()
    })
    .await
    .unwrap_err();
    assert!(
        matches!(&refused, ClientError::Api { status: 400, code, .. } if code == "invalid_filter"),
        "{refused:?}"
    );

    // What the plugin declares: its tool on the rail, its icon files, the
    // catalog, and the values of its field.
    let Some(IconRef::File { version }) = status.icon.clone() else {
        panic!("the plugin's icon file did not load: {status:?}");
    };
    let (bytes, served) = client.plugin_icon("fixture-wasm").await.unwrap();
    assert_eq!((bytes.as_slice(), served), (PLUGIN_SVG.as_bytes(), version));
    let (bytes, tool_version) = client.tool_icon("fixture-wasm", "items").await.unwrap();
    assert_eq!(bytes, TOOL_SVG.as_bytes());
    let tools = client.tools().await.unwrap();
    let tool = tools
        .iter()
        .find(|t| t.id == "fixture-wasm:items")
        .expect("enabled, its tool is on the rail");
    assert_eq!(
        tool.icon,
        Some(IconRef::File {
            version: tool_version
        })
    );
    assert_eq!(tool.view.resource, "items");
    assert_eq!(tool.state, PluginState::Ready);
    let missing = client.tool_icon("fixture-wasm", "nope").await.unwrap_err();
    assert!(
        matches!(&missing, ClientError::Api { status: 404, code, .. } if code == "tool_not_found"),
        "{missing:?}"
    );
    let catalog = client.catalog().await.unwrap();
    assert_eq!(catalog.filter_grammar, 1);
    let listed = catalog
        .plugins
        .iter()
        .find(|p| p.id == "fixture-wasm")
        .expect("enabled, it is in the catalog");
    assert_eq!(listed.resources[0].fields[0].key, "note");
    assert!(catalog.vocabulary.roles.iter().any(|r| r.name == "status"));
    assert_eq!(
        client
            .plugin_values("fixture-wasm", "items", "note")
            .await
            .unwrap(),
        ValuesPage {
            values: vec![],
            more: false
        }
    );

    // The compile cache is private to this user.
    let cache = home.path().join("cache").join("wasm");
    assert_eq!(
        fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
        0o700
    );

    // Neither the daemon's token nor a secret value reached its log.
    let token = read_lockfile(home.path())
        .unwrap()
        .expect("a lockfile")
        .token;
    let log = home.log();
    assert!(
        !log.contains(token.expose()),
        "the token is in the daemon log"
    );
    assert!(!log.contains(SECRET), "a secret is in the daemon log");
}
