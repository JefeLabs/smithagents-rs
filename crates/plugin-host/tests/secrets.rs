//! Secret sources: a secret's `Debug` output, fixed secrets, and the default
//! `resolve`. Where the daemon's secrets come from (`secrets.toml`, the
//! daemon's variables, a plugin's own command) is the server's secrets
//! service, tested there.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use smithagents_plugin_host::{
    Secret, SecretError, SecretSource, StaticSecrets, Unresolved, NOTHING_CONFIGURED, NOT_RESOLVED,
};
use smithagents_plugin_protocol::PluginId;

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
