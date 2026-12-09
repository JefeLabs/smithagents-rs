//! What the plugin holding a git host gives a container's clone and push for it, read now:
//! its credential, whether it signs anyone in, and why it gives none.
mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::hosts::{
    host_manifest, loaded, manager, plugin_row, role, role_with_compare, role_without_git,
    HostPlugin, HOST,
};
use smithagents_core::sign_ins::SignInState;
use smithagents_plugin_host::StaticSecrets;
use smithagents_server::events::EventBus;
use smithagents_server::hosts::held_git;
use smithagents_server::plugins::{Origin, PluginManager};
use smithagents_server::secrets::HeldGit;
use smithagents_server::store::Store;
use tempfile::TempDir;

const PLUG: &str = "hostplug";
/// The made-up value the holder's secret resolves to.
const TOKEN: &str = "made-up-held-token-4821";

/// A manager over one built-in plugin `hostplug`, named `Host Plug`, with `role` as its
/// `[provides.host]` (and whatever follows it in the manifest).
async fn holder(role: String) -> (PluginManager, TempDir) {
    let plugin = Arc::new(HostPlugin::default());
    let plugins = vec![loaded(
        &host_manifest(PLUG, "Host Plug", &role),
        Origin::Builtin,
        &plugin,
    )];
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e:?}"));
    let scratch = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let manager = manager(&store, &EventBus::new(4096), scratch.path(), plugins).await;
    (manager, scratch)
}

/// What `StaticSecrets` holds for the holder's `token`.
fn secrets() -> StaticSecrets {
    StaticSecrets(HashMap::from([(
        (PLUG.to_owned(), "token".to_owned()),
        TOKEN.to_owned(),
    )]))
}

#[tokio::test]
async fn a_ready_holder_with_git_gives_its_credential() {
    let (manager, _scratch) = holder(role(&[HOST])).await;
    let held = held_git(&manager, &secrets(), HOST, &[]).await;
    assert_eq!(held.signs_in.as_deref(), Some("Host Plug"));
    assert_eq!(held.why, None);
    let Some(credential) = held.credential else {
        panic!("no credential");
    };
    assert_eq!(
        (credential.user.as_str(), credential.host.as_str()),
        ("x-access-token", HOST)
    );
    assert!(
        credential.token.expose() == TOKEN,
        "the credential does not hold the holder's secret"
    );
}

#[tokio::test]
async fn a_turned_off_holder_gives_nothing_and_signs_in_no_one() {
    let (manager, _scratch) = holder(role(&[HOST])).await;
    manager
        .set_enabled(PLUG, false)
        .await
        .unwrap_or_else(|e| panic!("the plugin was not turned off: {e:?}"));
    let held = held_git(&manager, &secrets(), HOST, &[]).await;
    assert_eq!(
        (held.signs_in, held.credential.is_some(), held.why),
        (None, false, None)
    );
}

#[tokio::test]
async fn a_holder_that_cannot_run_says_its_own_state() {
    // The holder needs a setting it has not been given.
    let needy = format!(
        "{}[[settings]]\nkey = \"repos\"\nlabel = \"Repos\"\nkind = \"list\"\nrequired = true\n",
        role(&[HOST])
    );
    let (manager, _scratch) = holder(needy).await;
    // The row says signed in: the holder's own state is still the word given.
    let rows = [plugin_row(PLUG, SignInState::SignedIn, None)];
    let held = held_git(&manager, &secrets(), HOST, &rows).await;
    assert_eq!(held.signs_in.as_deref(), Some("Host Plug"));
    assert!(
        held.credential.is_none(),
        "a holder that cannot run gave a credential"
    );
    let Some(why) = held.why else {
        panic!("no reason");
    };
    assert!(
        why.starts_with("Host Plug cannot run now: ") && !why.ends_with('.'),
        "{why}"
    );
    assert!(
        !why.contains("signed in"),
        "the row's words were used: {why}"
    );
}

#[tokio::test]
async fn a_secret_that_does_not_resolve_says_the_row() {
    let (manager, _scratch) = holder(role(&[HOST])).await;
    let nothing = StaticSecrets(HashMap::new());
    let rows = [plugin_row(
        PLUG,
        SignInState::SignedOut,
        Some("No login on this computer."),
    )];
    let held = held_git(&manager, &nothing, HOST, &rows).await;
    assert_eq!(held.signs_in.as_deref(), Some("Host Plug"));
    assert!(held.credential.is_none());
    assert_eq!(
        held.why.as_deref(),
        Some("Host Plug's sign-in on this runtime: No login on this computer")
    );
    let rows = [plugin_row(PLUG, SignInState::SignedOut, None)];
    let held = held_git(&manager, &nothing, HOST, &rows).await;
    assert_eq!(
        held.why.as_deref(),
        Some("Host Plug's sign-in on this runtime: signed out")
    );
    let held = held_git(&manager, &nothing, HOST, &[]).await;
    assert_eq!(held.signs_in.as_deref(), Some("Host Plug"));
    assert_eq!(held.why, None, "no row, no reason");
}

#[tokio::test]
async fn a_role_without_git_signs_in_no_one() {
    let (manager, _scratch) = holder(role_without_git(&[HOST])).await;
    let held = held_git(&manager, &secrets(), HOST, &[]).await;
    assert_eq!(
        (held.signs_in, held.credential.is_some(), held.why),
        (None, false, None)
    );
}

#[tokio::test]
async fn no_holder_no_sign_in() {
    let (manager, _scratch) = holder(role(&[HOST])).await;
    let held = held_git(&manager, &secrets(), "git.example.org", &[]).await;
    assert_eq!(
        (held.signs_in, held.credential.is_some(), held.why),
        (None, false, None)
    );
}

#[tokio::test]
async fn the_holder_s_compare_is_read_whatever_its_state() {
    let template = format!("https://{HOST}/{{path}}/compare/{{base}}...{{head}}?expand=1");
    let (manager, _scratch) = holder(role_with_compare(&[HOST], &template)).await;
    let compare_of = |host: &str| manager.host_holder(host).and_then(|h| h.compare);
    assert_eq!(compare_of(HOST).as_deref(), Some(template.as_str()));
    manager
        .set_enabled(PLUG, false)
        .await
        .unwrap_or_else(|e| panic!("the plugin was not turned off: {e:?}"));
    assert_eq!(
        compare_of(HOST).as_deref(),
        Some(template.as_str()),
        "a holder turned off still declares its page"
    );
    assert_eq!(compare_of("git.example.org"), None, "no holder");
    let (plain, _scratch) = holder(role(&[HOST])).await;
    assert_eq!(
        plain.host_holder(HOST).and_then(|h| h.compare),
        None,
        "a role without a compare"
    );
}

#[tokio::test]
async fn the_debug_form_names_nothing() {
    let (manager, _scratch) = holder(role(&[HOST])).await;
    let held = held_git(&manager, &secrets(), HOST, &[]).await;
    let text = format!("{held:?}");
    assert!(
        !text.contains("Host Plug") && !text.contains(TOKEN),
        "{text}"
    );
    let failed = HeldGit {
        why: Some("Host Plug cannot run now: a sentence".into()),
        ..held
    };
    let text = format!("{failed:?}");
    assert!(
        !text.contains("sentence") && !text.contains("Host Plug"),
        "{text}"
    );
}
