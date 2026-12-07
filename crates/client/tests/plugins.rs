//! Plugins through the client, against the real `smithagentsd`: a packed
//! WebAssembly fixture installed in the home's `plugins/` directory is listed,
//! enabled, synced and read back, with what it declares: a tool, icon files
//! and a typed field.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use serde_json::json;
use smithagents_client::{ClientError, PluginItemsParams, SpawnOptions};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{
    IconRef, PluginState, ValuesPage, AGENT_COMMAND_LOOKED_UP, MISE_INSTALL_STARTED,
};

use common::{
    daemon_bin, ensure_ready, fake_claude, install_plugin, TestHome, PLUGIN_SVG, TOOL_SVG,
};

const PATIENCE: Duration = Duration::from_secs(60);
const SECRET: &str = "s3cr3t-value-for-the-client-test";

#[tokio::test]
async fn a_client_lists_enables_syncs_and_reads_a_wasm_plugin() {
    let bin = daemon_bin();
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap();
    install_plugin(home.path());
    let options = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--agy-bin".into(),
            home.path().join("no-agy").into(),
            "--codex-bin".into(),
            home.path().join("no-codex").into(),
        ],
        env: vec![(
            "SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN".into(),
            SECRET.into(),
        )],
    };
    let client = ensure_ready(&home, bin, &options).await;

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
        let expected = if matches!(odd, "" | "." | "..") {
            matches!(&err, ClientError::InvalidPathSegment)
        } else {
            matches!(&err, ClientError::Api { status: 404, .. })
        };
        assert!(expected, "{what} {odd:?}: {err:?}");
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
            matches!(&err, ClientError::InvalidPathSegment),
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

    // This daemon's overrides of the vocabulary, and a record's links.
    assert_eq!(
        client.plugin_vocabulary("fixture-wasm").await.unwrap(),
        PluginVocabulary {
            overrides: VocabularyOverrides::default(),
            not_honoured: vec![],
            notes: vec![]
        }
    );
    let body: VocabularyOverrides = serde_json::from_value(
        json!({"resources": [{"kind": "items", "fields": [{"key": "note", "role": "body"}]}]}),
    )
    .unwrap();
    assert_eq!(
        client
            .set_plugin_vocabulary("fixture-wasm", &body)
            .await
            .unwrap()
            .overrides,
        body
    );
    let status = client.plugin("fixture-wasm").await.unwrap();
    let note = status.resources[0]
        .fields
        .iter()
        .find(|f| f.key == "note")
        .expect("the declared field");
    assert_eq!(note.role.as_deref(), Some("body"));
    let bad: VocabularyOverrides = serde_json::from_value(
        json!({"resources": [{"kind": "items", "fields": [{"key": "note", "role": "mood"}]}]}),
    )
    .unwrap();
    let refused = client
        .set_plugin_vocabulary("fixture-wasm", &bad)
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, ClientError::Api { status: 400, code, .. } if code == "invalid_vocabulary"),
        "{refused:?}"
    );
    let links = client
        .record_links("fixture-wasm", "items", "item-1")
        .await
        .unwrap();
    assert!(links.agents.is_empty() && links.intents.is_empty());
    // An id with a `/` or a `#` asks for that record and no other (the unit test beside
    // `record_links` proves it arrives whole; here the route answers it as one unknown record).
    let missing = client
        .record_links("fixture-wasm", "items", "a/b#c")
        .await
        .unwrap_err();
    assert!(
        matches!(&missing, ClientError::Api { status: 404, code, .. } if code == "record_not_found"),
        "{missing:?}"
    );
    client
        .set_plugin_vocabulary("fixture-wasm", &VocabularyOverrides::default())
        .await
        .unwrap();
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
        not_found(
            "vocabulary of",
            odd,
            client.plugin_vocabulary(odd).await.unwrap_err(),
        );
        let err = client
            .set_plugin_vocabulary(odd, &VocabularyOverrides::default())
            .await
            .unwrap_err();
        not_found("set vocabulary of", odd, err);
        let err = client
            .record_links(odd, "items", "item-1")
            .await
            .unwrap_err();
        not_found("links of plugin", odd, err);
        let err = client
            .record_links("fixture-wasm", odd, "item-1")
            .await
            .unwrap_err();
        not_found("links of resource", odd, err);
    }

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

#[test]
fn a_home_whose_daemon_looked_a_program_up_fails_when_dropped() {
    let planted = |home: &TestHome| {
        std::fs::create_dir_all(home.path().join("run")).unwrap();
        std::fs::write(
            home.path().join("run").join("daemon.log"),
            format!("INFO x: {AGENT_COMMAND_LOOKED_UP} plugin=agy\n"),
        )
        .unwrap();
    };
    let dropped = |home: TestHome| {
        let log = home.path().join("run").join("daemon.log");
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(home)))
            .expect_err("the drop fails");
        let text = panic.downcast_ref::<String>().expect("a panic with text");
        assert!(text.contains(&log.display().to_string()), "{text}");
        text.clone()
    };
    let home = TestHome::new();
    planted(&home);
    assert!(dropped(home).contains(AGENT_COMMAND_LOOKED_UP));
    // A log that is there and cannot be read fails too.
    let home = TestHome::new();
    std::fs::create_dir_all(home.path().join("run").join("daemon.log")).unwrap();
    assert!(dropped(home).contains("could not be read"));
    let home = TestHome::new();
    planted(&home);
    home.allow_program_lookup();
    drop(home); // opted out: no panic
}

#[test]
fn a_home_whose_daemon_installed_mise_fails_when_dropped_whatever_it_opted_out_of() {
    for opted_out in [false, true] {
        let home = TestHome::new();
        std::fs::create_dir_all(home.path().join("run")).unwrap();
        let log = home.path().join("run").join("daemon.log");
        std::fs::write(&log, format!("INFO x: {MISE_INSTALL_STARTED}\n")).unwrap();
        if opted_out {
            home.allow_program_lookup();
        }
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(home)))
            .expect_err("the drop fails");
        let text = panic.downcast_ref::<String>().expect("a panic with text");
        assert!(text.contains(MISE_INSTALL_STARTED), "{text}");
        assert!(text.contains(&log.display().to_string()), "{text}");
    }
    assert_eq!(
        MISE_INSTALL_STARTED,
        "mise is not installed, so the daemon installs its published release for its own user"
    );
}
