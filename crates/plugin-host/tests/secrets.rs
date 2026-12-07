//! Secret sources: a secret's `Debug` output, fixed secrets, the default
//! `resolve` and the default `command_env`. Where the daemon's secrets come
//! from (`secrets.toml`, the daemon's variables, a plugin's own command) is
//! the server's secrets service, tested there.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use smithagents_plugin_host::{
    Secret, SecretError, SecretSource, StaticSecrets, Unresolved, NOTHING_CONFIGURED, NOT_RESOLVED,
};
use smithagents_plugin_protocol::{CommandDecl, PluginId};

#[test]
fn the_platform_s_names_are_public_and_name_no_secret() {
    let names = smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST;
    if cfg!(unix) {
        assert!(names.contains(&"SSH_AUTH_SOCK"), "{names:?}");
    }
    for name in names {
        assert!(!name.starts_with("SMITHAGENTS_"), "{name}");
        assert!(
            !["TOKEN", "SECRET", "PASSWORD"]
                .iter()
                .any(|word| name.contains(word)),
            "{name}"
        );
    }
}

fn id(s: &str) -> PluginId {
    s.parse().unwrap()
}

async fn value(source: &dyn SecretSource, plugin: &str, key: &str) -> Option<String> {
    source
        .get(&id(plugin), key)
        .await
        .unwrap()
        .map(|s| s.expose().to_string())
}

#[tokio::test]
async fn static_secrets_and_the_secret_debug_output() {
    let mut map = HashMap::new();
    map.insert(
        ("static-plug".to_string(), "token".to_string()),
        "static-5ecret".to_string(),
    );
    let secrets = StaticSecrets(map);

    let secret = secrets
        .get(&id("static-plug"), "token")
        .await
        .unwrap()
        .unwrap();

    assert_eq!(secret.expose(), "static-5ecret");
    assert_eq!(format!("{secret:?}"), "Secret(..)");
    assert_eq!(format!("{secret:#?}"), "Secret(..)");
    assert!(secrets
        .get(&id("static-plug"), "other")
        .await
        .unwrap()
        .is_none());
    assert!(secrets
        .get(&id("other-plug"), "token")
        .await
        .unwrap()
        .is_none());
    // A source that remembers nothing has nothing to forget.
    secrets.forget(&id("static-plug"));
    assert_eq!(
        value(&secrets, "static-plug", "token").await.as_deref(),
        Some("static-5ecret")
    );
}

/// A source that cannot resolve anything.
struct Broken;

#[async_trait]
impl SecretSource for Broken {
    async fn get(&self, _: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        Err(SecretError::NotUnicode {
            name: "SOMETHING".into(),
        })
    }
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Everything this test binary logs, from the first call on.
fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

#[tokio::test]
async fn a_source_s_resolve_says_why_there_is_no_value() {
    let logs = logs();
    let fixed = StaticSecrets(HashMap::from([(
        ("p-plug".into(), "token".into()),
        "v".into(),
    )]));
    assert_eq!(
        fixed
            .resolve(&id("p-plug"), "token")
            .await
            .unwrap()
            .expose(),
        "v"
    );
    assert_eq!(
        fixed.resolve(&id("p-plug"), "other").await.unwrap_err(),
        Unresolved(NOTHING_CONFIGURED.into())
    );
    // A source whose `get` fails: its error is logged, never the sentence.
    let err = Broken.resolve(&id("p-plug"), "token").await.unwrap_err();
    assert_eq!(err, Unresolved(NOT_RESOLVED.into()));
    assert!(!err.0.contains("SOMETHING"));
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(
        text.lines().any(|l| l.contains("plugin=p-plug")
            && l.contains("key=token")
            && l.contains("environment variable SOMETHING is not valid UTF-8")),
        "{text}"
    );
}

/// A command as a manifest declares it, with `env`. `CommandDecl` can gain
/// fields, so it is read here, as a manifest is.
fn command_with_env(env: serde_json::Value) -> CommandDecl {
    serde_json::from_value(serde_json::json!({
        "name": "acme-cli",
        "label": "Acme CLI",
        "env": env,
    }))
    .unwrap()
}

/// `env-plug`'s secrets, by key.
fn env_plug(secrets: &[(&str, &str)]) -> StaticSecrets {
    StaticSecrets(
        secrets
            .iter()
            .map(|(key, value)| (("env-plug".to_string(), key.to_string()), value.to_string()))
            .collect(),
    )
}

/// Counts the secrets it is asked for.
struct Counting {
    inner: StaticSecrets,
    gets: AtomicUsize,
}

#[async_trait]
impl SecretSource for Counting {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.inner.get(plugin, key).await
    }
}

#[tokio::test]
async fn command_env_names_the_first_secret_that_does_not_resolve() {
    let plugin = id("env-plug");
    let decl = command_with_env(serde_json::json!({ "A_VAR": "one", "B_VAR": "two" }));
    assert_eq!(
        env_plug(&[("one", "one-5ecret")])
            .command_env(&plugin, &decl)
            .await
            .unwrap_err(),
        (
            "two".to_string(),
            Unresolved("nothing is configured for it".into())
        )
    );
    let vars = env_plug(&[("one", "one-5ecret"), ("two", "two-5ecret")])
        .command_env(&plugin, &decl)
        .await
        .unwrap();
    let shown: Vec<(&str, &str)> = vars
        .iter()
        .map(|(name, value)| (name.as_str(), value.expose()))
        .collect();
    assert_eq!(shown, [("A_VAR", "one-5ecret"), ("B_VAR", "two-5ecret")]);
    assert!(!format!("{vars:?}").contains("5ecret"), "{vars:?}");

    // The first by the variables' order, which is the map's, and nothing is
    // asked for after it: a provider behind a later one is not run.
    let decl = command_with_env(serde_json::json!({ "Z_VAR": "one", "A_VAR": "two" }));
    let counting = Counting {
        inner: env_plug(&[]),
        gets: AtomicUsize::new(0),
    };
    assert_eq!(
        counting.command_env(&plugin, &decl).await.unwrap_err(),
        ("two".to_string(), Unresolved(NOTHING_CONFIGURED.into()))
    );
    assert_eq!(counting.gets.load(Ordering::Relaxed), 1);
    // A source whose `get` fails: the key and the sentence, none of the error.
    assert_eq!(
        Broken.command_env(&plugin, &decl).await.unwrap_err(),
        ("two".to_string(), Unresolved(NOT_RESOLVED.into()))
    );
    // Two variables may name one secret: each is given it.
    let decl = command_with_env(serde_json::json!({ "A_VAR": "one", "B_VAR": "one" }));
    let vars = env_plug(&[("one", "one-5ecret")])
        .command_env(&plugin, &decl)
        .await
        .unwrap();
    let names: Vec<&str> = vars.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["A_VAR", "B_VAR"]);

    // A command without `env` asks for nothing.
    let counting = Counting {
        inner: env_plug(&[("one", "one-5ecret")]),
        gets: AtomicUsize::new(0),
    };
    let none = command_with_env(serde_json::json!({}));
    assert!(counting
        .command_env(&plugin, &none)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(counting.gets.load(Ordering::Relaxed), 0);
}
