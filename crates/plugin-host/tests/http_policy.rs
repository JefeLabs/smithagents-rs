//! The HTTP policy, end to end through `CallHandle::http`.
//!
//! Nothing here leaves the machine. Allowed requests go to a local axum server
//! at `http://127.0.0.1:<port>` through `allow_insecure_loopback`; the only name
//! ever resolved is `localhost` (added to the manifest in code, see
//! [`manifest`]). Every denied request must leave the server untouched: no TCP
//! connection and no request.

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
mod common;

use common::TestServer;
use smithagents_plugin_host::{
    CallHandle, CallPurpose, HostServices, HttpPolicy, PlannedTarget, Secret, SecretError,
    SecretSource, StaticSecrets,
};
use smithagents_plugin_protocol::{
    Auth, HttpError, HttpMethod, HttpRequest, HttpResponse, LogLevel, Manifest, PluginId,
};

const TOKEN: &str = "tok-5ecret-value-1";
const USER: &str = "usr-5ecret-value-2";
const PASSWORD: &str = "pw-5ecret-value-3";
const API_KEY: &str = "key-5ecret-value-4";
const SECRET_VALUES: [&str; 4] = [TOKEN, USER, PASSWORD, API_KEY];

const MIB: usize = 1024 * 1024;

const MANIFEST: &str = r#"
id = "test-plug"
name = "Test plugin"
version = "0.1.0"
contract = 1
host = "in-process"
hosts = ["fixture.invalid", "other.invalid"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["fixture.invalid"]

[[secrets]]
key = "user"
label = "User"
hosts = ["fixture.invalid"]

[[secrets]]
key = "password"
label = "Password"
hosts = ["fixture.invalid"]

[[secrets]]
key = "api-key"
label = "API key"
hosts = ["fixture.invalid", "other.invalid"]

[[secrets]]
key = "unset"
label = "Declared but never configured"
hosts = ["fixture.invalid"]
"#;

// ---------------------------------------------------------------- helpers

/// The test manifest plus `localhost`, the one name that resolves without the
/// network. `Manifest::parse` refuses it (it has no dot), so it is added here,
/// after parsing, to reach the policy's own checks and the resolver. Every
/// secret except `token` may also be sent there.
fn manifest() -> Manifest {
    let mut m = Manifest::parse(MANIFEST).unwrap();
    m.hosts_mut_for_test().push("localhost".into());
    for secret in m
        .secrets_mut_for_test()
        .iter_mut()
        .filter(|s| s.key != "token")
    {
        secret.hosts.push("localhost".into());
    }
    m
}

fn secrets_with(token: &str) -> Arc<StaticSecrets> {
    let mut map = HashMap::new();
    for (key, value) in [
        ("token", token),
        ("user", USER),
        ("password", PASSWORD),
        ("api-key", API_KEY),
    ] {
        map.insert(
            ("test-plug".to_string(), key.to_string()),
            value.to_string(),
        );
    }
    Arc::new(StaticSecrets(map))
}

fn services(policy: HttpPolicy) -> Arc<HostServices> {
    Arc::new(HostServices::new(&manifest(), secrets_with(TOKEN), policy).unwrap())
}

fn loopback() -> HttpPolicy {
    HttpPolicy {
        allow_insecure_loopback: true,
        ..HttpPolicy::default()
    }
}

fn sync_call(policy: HttpPolicy) -> CallHandle {
    services(policy).begin_call(CallPurpose::Sync)
}

fn request(method: HttpMethod, url: &str) -> HttpRequest {
    HttpRequest::new(method, url)
}

fn get(url: &str) -> HttpRequest {
    request(HttpMethod::Get, url)
}

fn with_auth(url: &str, auth: Auth) -> HttpRequest {
    get(url).with_auth(Some(auth))
}

fn assert_no_secret(text: &str) {
    for value in SECRET_VALUES {
        assert!(!text.contains(value), "a secret value leaked into {text:?}");
    }
}

/// Checks that neither rendering of the error carries a secret value.
fn checked(err: HttpError) -> HttpError {
    assert_no_secret(&format!("{err:?}"));
    assert_no_secret(&err.to_string());
    err
}

fn ok(result: Result<HttpResponse, HttpError>) -> HttpResponse {
    match result {
        Ok(resp) => resp,
        Err(err) => panic!("expected a response, got {:?}", checked(err)),
    }
}

/// Asserts a `Denied` whose reason contains `needle`, and returns the reason.
fn denied(result: Result<HttpResponse, HttpError>, needle: &str) -> String {
    match result.map_err(checked) {
        Err(HttpError::Denied { reason }) => {
            assert!(
                reason.contains(needle),
                "reason {reason:?} does not mention {needle:?}"
            );
            reason
        }
        other => panic!("expected Denied mentioning {needle:?}, got {other:?}"),
    }
}

// ---------------------------------------------------------------- allowed requests

#[tokio::test]
async fn a_get_returns_status_headers_and_body() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let resp = ok(call.http(get(&server.url("/ok"))).await);

    assert_eq!(resp.status, 200);
    assert_eq!(resp.header("x-test"), Some("yes"));
    assert_eq!(resp.body, b"hello");
    assert_eq!(server.paths(), ["/ok"]);
    assert_eq!(server.shared.seen.lock().unwrap()[0].method, "GET");
}

#[tokio::test]
async fn a_head_is_allowed_during_a_sync() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let resp = ok(call
        .http(request(HttpMethod::Head, &server.url("/ok")))
        .await);

    assert_eq!(resp.status, 200);
    assert!(resp.body.is_empty());
    assert_eq!(server.shared.seen.lock().unwrap()[0].method, "HEAD");
}

#[tokio::test]
async fn bearer_auth_arrives_as_an_authorization_header() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let auth = Auth::Bearer {
        secret: "token".into(),
    };
    ok(call.http(with_auth(&server.url("/echo"), auth)).await);

    let expected = format!("Bearer {TOKEN}");
    assert_eq!(server.last_headers()["authorization"], expected.as_str());
}

#[tokio::test]
async fn basic_auth_arrives_as_an_authorization_header() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let auth = Auth::Basic {
        user_secret: "user".into(),
        password_secret: "password".into(),
    };
    ok(call.http(with_auth(&server.url("/echo"), auth)).await);

    let expected = format!("Basic {}", STANDARD.encode(format!("{USER}:{PASSWORD}")));
    assert_eq!(server.last_headers()["authorization"], expected.as_str());
}

#[tokio::test]
async fn header_auth_arrives_in_the_named_header_and_refuses_collision() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let auth = || Auth::Header {
        name: "X-Api-Key".into(),
        secret: "api-key".into(),
    };
    ok(call.http(with_auth(&server.url("/echo"), auth())).await);

    let headers = server.last_headers();
    let values: Vec<_> = headers.get_all("x-api-key").iter().collect();
    assert_eq!(values, [API_KEY]);
    assert!(headers.get("authorization").is_none());

    let mut colliding = with_auth(&server.url("/echo"), auth());
    colliding
        .headers
        .push(("x-api-key".into(), "plugin-chosen".into()));
    denied(
        call.http(colliding).await,
        "a request may not set the x-api-key header that its credential fills",
    );
    assert_eq!(server.paths().len(), 1);
}

#[tokio::test]
async fn header_auth_may_fill_authorization() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let auth = Auth::Header {
        name: "Authorization".into(),
        secret: "api-key".into(),
    };
    ok(call.http(with_auth(&server.url("/echo"), auth)).await);

    assert_eq!(server.last_headers()["authorization"], API_KEY);
}

#[tokio::test]
async fn header_auth_may_not_name_routing_or_framing_headers() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    for name in [
        "Host",
        "cookie",
        "Connection",
        "content-length",
        "Transfer-Encoding",
        "Upgrade",
        "TE",
        "trailer",
        "Proxy-Authorization",
        "proxy-anything",
        "X-HTTP-Method-Override",
        "x-http-method",
        "X-Method-Override",
    ] {
        let auth = Auth::Header {
            name: name.into(),
            secret: "api-key".into(),
        };
        denied(
            call.http(with_auth(&server.url("/echo"), auth)).await,
            "may not set",
        );
    }
    for name in ["bad name", "", "x:y"] {
        let auth = Auth::Header {
            name: name.into(),
            secret: "api-key".into(),
        };
        denied(
            call.http(with_auth(&server.url("/echo"), auth)).await,
            "header name",
        );
    }

    server.assert_untouched();
}

#[tokio::test]
async fn plugin_headers_are_sent() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let mut req = get(&server.url("/echo"));
    req.headers
        .push(("Accept".into(), "application/json".into()));
    req.headers.push(("X-Custom".into(), "one".into()));
    ok(call.http(req).await);

    let headers = server.last_headers();
    assert_eq!(headers["accept"], "application/json");
    assert_eq!(headers["x-custom"], "one");
}

#[tokio::test]
async fn a_redirect_is_returned_and_not_followed() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let auth = Auth::Bearer {
        secret: "token".into(),
    };
    let resp = ok(call.http(with_auth(&server.url("/redirect"), auth)).await);

    assert_eq!(resp.status, 302);
    assert_eq!(resp.header("location"), Some("/target"));
    assert_eq!(
        server.paths(),
        ["/redirect"],
        "the redirect target was requested"
    );
}

#[tokio::test]
async fn a_body_over_the_cap_is_too_large() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let exact = ok(call.http(get(&server.url("/exact"))).await);
    assert_eq!(exact.body.len(), 5 * MIB);

    let err = checked(call.http(get(&server.url("/big"))).await.unwrap_err());
    assert_eq!(err, HttpError::TooLarge);
}

#[tokio::test]
async fn a_slow_server_is_a_timeout() {
    let server = TestServer::start().await;
    let call = sync_call(HttpPolicy {
        timeout: Duration::from_millis(200),
        ..loopback()
    });

    let started = Instant::now();
    let err = checked(call.http(get(&server.url("/slow"))).await.unwrap_err());

    assert_eq!(err, HttpError::Timeout);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn the_51st_request_in_one_call_is_denied_and_a_new_call_starts_at_zero() {
    let server = TestServer::start().await;
    let services = services(loopback());
    let call = services.begin_call(CallPurpose::Sync);

    for _ in 0..50 {
        ok(call.http(get(&server.url("/ok"))).await);
    }
    denied(call.http(get(&server.url("/ok"))).await, "50");
    assert_eq!(server.requests(), 50);

    // A clone shares the call's budget.
    denied(call.clone().http(get(&server.url("/ok"))).await, "50");

    let next = services.begin_call(CallPurpose::Sync);
    ok(next.http(get(&server.url("/ok"))).await);
    assert_eq!(server.requests(), 51);
}

// ---------------------------------------------------------------- denied requests

#[tokio::test]
async fn a_secret_is_sent_only_to_its_own_hosts() {
    let server = TestServer::start().await;
    let call = sync_call(HttpPolicy::default());

    // `token` is bound to fixture.invalid; localhost is declared for the plugin
    // but not for that secret.
    let token = Auth::Bearer {
        secret: "token".into(),
    };
    let reason = denied(
        call.http(with_auth("https://localhost/", token)).await,
        "is not allowed for host",
    );
    assert!(
        reason.contains("\"token\"") && reason.contains("localhost"),
        "{reason}"
    );
    let basic = Auth::Basic {
        user_secret: "user".into(),
        password_secret: "token".into(),
    };
    denied(
        call.http(with_auth("https://localhost/", basic)).await,
        "is not allowed for host",
    );
    let header = Auth::Header {
        name: "X-Api-Key".into(),
        secret: "token".into(),
    };
    denied(
        call.http(with_auth("https://localhost/", header)).await,
        "is not allowed for host",
    );

    // A secret bound to localhost gets past the binding and is stopped only by
    // the address filter.
    let api_key = Auth::Bearer {
        secret: "api-key".into(),
    };
    denied(
        call.http(with_auth("https://localhost/", api_key)).await,
        "resolves only to",
    );

    server.assert_untouched();
}

#[tokio::test]
async fn under_the_loopback_exemption_any_declared_secret_may_be_sent() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    let token = Auth::Bearer {
        secret: "token".into(),
    };
    ok(call.http(with_auth(&server.url("/echo"), token)).await);

    assert_eq!(
        server.last_headers()["authorization"],
        format!("Bearer {TOKEN}").as_str()
    );
}

#[tokio::test]
async fn url_rules_without_the_loopback_exemption() {
    let server = TestServer::start().await;
    let call = sync_call(HttpPolicy::default());

    // Plain http, even to the local server.
    denied(call.http(get(&server.url("/ok"))).await, "https");
    denied(call.http(get("http://localhost/")).await, "https");
    // Undeclared hosts, including a trailing dot.
    denied(
        call.http(get("https://undeclared.invalid/")).await,
        "not declared",
    );
    denied(call.http(get("https://localhost./")).await, "not declared");
    denied(
        call.http(get("https://sub.localhost/")).await,
        "not declared",
    );
    // IP literals in every spelling the URL parser accepts.
    for url in [
        format!("https://127.0.0.1:{}/", server.port),
        "https://127.0.0.1/".to_string(),
        "https://[::1]/".to_string(),
        "https://[::ffff:127.0.0.1]/".to_string(),
        "https://0x7f.0x0.0x0.0x1/".to_string(),
        "https://2130706433/".to_string(),
        "https://8.8.8.8/".to_string(),
    ] {
        denied(call.http(get(&url)).await, "IP address");
    }
    // Any port but 443.
    denied(call.http(get("https://localhost:8443/")).await, "port 8443");
    denied(call.http(get("https://localhost:80/")).await, "port 80");
    // User info.
    denied(
        call.http(get("https://user:pw@localhost/")).await,
        "user name or password",
    );
    denied(
        call.http(get("https://user@localhost/")).await,
        "user name or password",
    );
    // Not a URL at all.
    denied(call.http(get("not a url")).await, "invalid URL");

    server.assert_untouched();
}

#[tokio::test]
async fn a_host_differing_only_by_case_passes_the_host_check() {
    let call = sync_call(HttpPolicy::default());

    // `LOCALHOST` matches the declared `localhost`, so the request gets past the
    // URL rules and is stopped only by the address filter, inside the resolver
    // reqwest connects through: every address of localhost is loopback.
    denied(
        call.http(get("https://LOCALHOST/")).await,
        "resolves only to",
    );
}

#[tokio::test]
async fn a_declared_host_that_resolves_to_loopback_is_denied() {
    // The exemption covers http://127.0.0.1 only; names are always filtered.
    for policy in [HttpPolicy::default(), loopback()] {
        let call = sync_call(policy);
        denied(
            call.http(get("https://localhost/")).await,
            "resolves only to",
        );
    }
}

/// The rules that do not depend on the URL, against `base`.
async fn assert_request_rules(call: &CallHandle, base: &str) {
    for method in [
        HttpMethod::Post,
        HttpMethod::Put,
        HttpMethod::Patch,
        HttpMethod::Delete,
    ] {
        denied(call.http(request(method, base)).await, "GET and HEAD");
    }

    for (name, value) in [
        ("Authorization", "Bearer plugin-made"),
        ("cookie", "session=1"),
        ("HOST", "elsewhere.invalid"),
        ("Proxy-Authorization", "Basic x"),
        ("proxy-connection", "keep-alive"),
        ("Transfer-Encoding", "chunked"),
        ("content-length", "0"),
        // A sync only reads: no asking the server to treat this GET as a write.
        ("X-HTTP-Method-Override", "DELETE"),
        ("x-http-method", "PUT"),
        ("X-Method-Override", "POST"),
    ] {
        let mut req = get(base);
        req.headers.push(("Accept".into(), "*/*".into()));
        req.headers.push((name.into(), value.into()));
        denied(call.http(req).await, "may not set");
    }

    let mut req = get(base);
    req.headers.push(("bad header".into(), "x".into()));
    denied(call.http(req).await, "header name");
    let mut req = get(base);
    req.headers.push(("x-ok".into(), "line\nbreak".into()));
    denied(call.http(req).await, "header value");

    let undeclared = Auth::Bearer {
        secret: "nope".into(),
    };
    denied(call.http(with_auth(base, undeclared)).await, "not declared");
    let undeclared_password = Auth::Basic {
        user_secret: "user".into(),
        password_secret: "nope".into(),
    };
    denied(
        call.http(with_auth(base, undeclared_password)).await,
        "not declared",
    );
    let host_header = Auth::Header {
        name: "Host".into(),
        secret: "api-key".into(),
    };
    denied(call.http(with_auth(base, host_header)).await, "may not set");

    let unset = Auth::Bearer {
        secret: "unset".into(),
    };
    let err = checked(call.http(with_auth(base, unset)).await.unwrap_err());
    assert_eq!(
        err,
        HttpError::SecretMissing {
            key: "unset".into()
        }
    );

    let mut req = request(HttpMethod::Get, base);
    req.body = Some(vec![0; MIB + 1]);
    denied(call.http(req).await, "larger than");
    for method in [HttpMethod::Get, HttpMethod::Head] {
        let mut req = request(method, base);
        req.body = Some(b"x".to_vec());
        denied(call.http(req).await, "may not send a request body");
    }
}

#[tokio::test]
async fn request_rules_without_the_loopback_exemption() {
    let server = TestServer::start().await;
    let call = sync_call(HttpPolicy::default());

    assert_request_rules(&call, "https://localhost/").await;

    server.assert_untouched();
}

#[tokio::test]
async fn request_rules_still_apply_under_the_loopback_exemption() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());

    assert_request_rules(&call, &server.url("/echo")).await;
    let with_user = format!("http://user:pw@127.0.0.1:{}/echo", server.port);
    denied(call.http(get(&with_user)).await, "user name or password");

    server.assert_untouched();
}

#[tokio::test]
async fn the_loopback_exemption_covers_only_plain_http_to_127_0_0_1() {
    let server = TestServer::start().await;
    let call = sync_call(loopback());
    let port = server.port;

    denied(
        call.http(get(&format!("https://127.0.0.1:{port}/"))).await,
        "IP address",
    );
    denied(
        call.http(get(&format!("http://localhost:{port}/"))).await,
        "https",
    );
    denied(
        call.http(get(&format!("http://[::1]:{port}/"))).await,
        "https",
    );
    denied(
        call.http(get(&format!("http://127.0.0.2:{port}/"))).await,
        "https",
    );

    server.assert_untouched();
}

#[tokio::test]
async fn a_secret_that_is_not_a_valid_header_value_is_denied_without_echoing_it() {
    let server = TestServer::start().await;
    let bad = format!("{TOKEN}\r\nX-Injected: 1");
    let services =
        Arc::new(HostServices::new(&manifest(), secrets_with(&bad), loopback()).unwrap());
    let call = services.begin_call(CallPurpose::Sync);

    let auth = Auth::Bearer {
        secret: "token".into(),
    };
    let reason = denied(
        call.http(with_auth(&server.url("/echo"), auth)).await,
        "not a valid header value",
    );
    assert!(reason.contains("\"token\""), "{reason}");

    server.assert_untouched();
}

/// A plugin whose `config` secret only its command uses: named by the
/// command's `env`, it has no hosts, though the manifest declares one.
const COMMAND_ONLY: &str = r#"
id = "vault-plug"
name = "Vault plugin"
version = "0.1.0"
contract = 1
host = "in-process"
hosts = ["fixture.invalid"]

[[commands]]
name = "acme-cli"
label = "Acme CLI"
env = { ACME_CONFIG = "config" }

[[secrets]]
key = "config"
label = "Device configuration"
"#;

const CONFIG: &str = "cfg-5ecret-value-5";

#[tokio::test]
async fn a_secret_with_no_hosts_is_sent_nowhere_not_even_to_loopback() {
    let server = TestServer::start().await;
    let mut manifest = Manifest::parse(COMMAND_ONLY).unwrap();
    assert!(manifest.secrets()[0].hosts.is_empty());
    // As in `manifest`: localhost reaches the policy's own checks.
    manifest.hosts_mut_for_test().push("localhost".into());
    let secrets = Arc::new(StaticSecrets(HashMap::from([(
        ("vault-plug".to_string(), "config".to_string()),
        CONFIG.to_string(),
    )])));

    for (policy, url) in [
        (loopback(), server.url("/echo")),
        (HttpPolicy::default(), "https://localhost/".to_string()),
    ] {
        let services = HostServices::new(&manifest, secrets.clone(), policy).unwrap();
        let call = Arc::new(services).begin_call(CallPurpose::Sync);
        for auth in [
            Auth::Bearer {
                secret: "config".into(),
            },
            Auth::Basic {
                user_secret: "config".into(),
                password_secret: "config".into(),
            },
            Auth::Header {
                name: "X-Api-Key".into(),
                secret: "config".into(),
            },
        ] {
            let result = call.http(with_auth(&url, auth)).await;
            if let Err(e) = &result {
                assert!(!format!("{e:?}").contains(CONFIG), "{e:?}");
            }
            let reason = denied(result, "is not allowed in any request");
            assert_eq!(reason, "secret \"config\" is not allowed in any request");
        }
    }

    server.assert_untouched();
}

// ---------------------------------------------------------------- construction

#[test]
fn a_manifest_host_the_url_parser_reads_as_an_ip_is_refused() {
    // `Manifest::parse` refuses this host; a manifest built in code can still
    // carry it, and a URL parser reads it as 127.0.0.1.
    let mut manifest = manifest();
    *manifest.hosts_mut_for_test() = vec!["0x7f.0x0.0x0.0x1".into()];

    let err = HostServices::new(&manifest, secrets_with(TOKEN), HttpPolicy::default())
        .expect_err("an IP-like host must be refused");

    assert!(err.to_string().contains("0x7f.0x0.0x0.0x1"), "{err}");
    assert_no_secret(&err.to_string());
    assert_no_secret(&format!("{err:?}"));
}

#[test]
fn the_default_policy_is_the_plan_decisions() {
    let policy = HttpPolicy::default();
    assert!(!policy.allow_insecure_loopback);
    assert_eq!(policy.timeout, Duration::from_secs(30));
    assert_eq!(policy.max_response_bytes, 5 * MIB);
    assert_eq!(policy.max_request_bytes, MIB);
    assert_eq!(policy.max_requests_per_call, 50);
}

#[test]
fn a_call_handle_and_its_requests_can_cross_threads() {
    fn shareable<T: Send + Sync + Clone + 'static>(_: &T) {}
    fn sendable<F: std::future::Future + Send + 'static>(_: F) {}

    let call = sync_call(HttpPolicy::default());
    shareable(&call);
    let owned = call.clone();
    // Built, never polled: only the type is checked.
    sendable(async move { owned.http(get("https://localhost/")).await });
}

// ---------------------------------------------------------------- logging

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn log_names_the_plugin_and_truncates_the_message_to_2_kib() {
    let captured = Captured::default();
    let sink = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .finish();
    let call = sync_call(HttpPolicy::default());

    tracing::subscriber::with_default(subscriber, || {
        call.log(LogLevel::Warn, &"a".repeat(5000));
        call.log(
            LogLevel::Info,
            "fake\nline \u{1b}[31mred \u{202e}rev \u{2028}sep \u{2066}iso \u{2069}",
        );
        // Escaped first, then cut: 3000 newlines become 1024 `\n` pairs.
        call.log(LogLevel::Error, &"\n".repeat(3000));
    });

    let out = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].contains("WARN"), "{}", lines[0]);
    assert!(lines[0].contains("test-plug"), "{}", lines[0]);
    assert!(lines[0].contains(&"a".repeat(2048)), "message cut short");
    assert!(
        !lines[0].contains(&"a".repeat(2049)),
        "message not truncated"
    );
    assert!(lines[1].contains("INFO") && lines[1].contains("test-plug"));
    for c in ['\u{1b}', '\u{202e}', '\u{2028}', '\u{2066}', '\u{2069}'] {
        assert!(!out.contains(c), "{c:?} reaches the log");
    }
    assert!(lines[1].contains("\\u{202e}rev"), "{}", lines[1]);
    assert!(lines[2].contains("ERROR"), "{}", lines[2]);
    assert!(lines[2].contains(&"\\n".repeat(1024)), "escapes cut short");
    assert!(
        !lines[2].contains(&"\\n".repeat(1025)),
        "escaped text not cut"
    );
}

#[test]
fn a_call_logs_at_most_100_lines_then_says_once_that_it_dropped_the_rest() {
    let captured = Captured::default();
    let sink = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .finish();
    let services = services(HttpPolicy::default());
    let call = services.begin_call(CallPurpose::Sync);
    let clone = call.clone();

    tracing::subscriber::with_default(subscriber, || {
        // Clones share the count, like the request budget.
        for n in 0..150 {
            let handle = if n % 2 == 0 { &call } else { &clone };
            handle.log(LogLevel::Info, &format!("line {n}"));
        }
        // A new call starts at zero.
        services
            .begin_call(CallPurpose::Sync)
            .log(LogLevel::Info, "next call");
    });

    let out = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 102, "{out}");
    assert!(lines[99].contains("line 99 "), "{}", lines[99]);
    assert!(!out.contains("line 100"), "{out}");
    assert!(lines[100].contains("WARN"), "{}", lines[100]);
    assert!(lines[100].contains("test-plug"), "{}", lines[100]);
    assert!(
        lines[100].contains("further log lines from this call were dropped"),
        "{}",
        lines[100]
    );
    assert!(lines[101].contains("next call"), "{}", lines[101]);
}

// ---------------------------------------------------------------- purposes

/// The methods that write.
const WRITES: [HttpMethod; 4] = [
    HttpMethod::Post,
    HttpMethod::Put,
    HttpMethod::Patch,
    HttpMethod::Delete,
];

/// The headers that ask a server to treat a request as another method.
const METHOD_OVERRIDES: [&str; 3] = [
    "X-HTTP-Method-Override",
    "X-HTTP-Method",
    "X-Method-Override",
];

/// The headers that ask a server to act on another path than the URL's.
const PATH_OVERRIDES: [&str; 2] = ["X-Original-URL", "X-Rewrite-URL"];

#[tokio::test]
async fn a_plan_or_a_completion_may_only_read() {
    let server = TestServer::start().await;
    let services = services(loopback());
    let base = server.url("/ok");
    for (purpose, during) in [
        (CallPurpose::Plan, "while planning an action"),
        (CallPurpose::Complete, "while reading an action's answers"),
    ] {
        let call = services.begin_call(purpose);
        assert_eq!(ok(call.http(get(&base)).await).status, 200);
        for method in WRITES {
            let reason = denied(call.http(request(method, &base)).await, "only GET and HEAD");
            assert!(reason.contains(during), "{reason}");
        }
        // A body, even on a read.
        let mut req = get(&base);
        req.body = Some(b"a note".to_vec());
        let reason = denied(call.http(req).await, "no request body may be sent");
        assert!(reason.contains(during), "{reason}");
    }
    assert_eq!(
        server.methods(),
        ["GET", "GET"],
        "the server saw only the GETs"
    );
}

/// Each of `names` as it is and with every `-` written `_`, which some
/// servers read the same.
fn both_spellings(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .flat_map(|name| [name.to_string(), name.replace('-', "_")])
        .collect()
}

/// Asserts that `http` refuses a request carrying the header `name`, as a
/// plugin's header and as the one an `Auth::Header` fills, with the
/// sentences every such refusal has.
async fn refuses_header<F, Fut>(http: F, base: &str, name: &str)
where
    F: Fn(HttpRequest) -> Fut,
    Fut: std::future::Future<Output = Result<HttpResponse, HttpError>>,
{
    let lower = name.to_ascii_lowercase();
    let mut req = get(base);
    req.headers.push((name.into(), "DELETE".into()));
    let reason = denied(http(req).await, "may not set");
    assert_eq!(reason, format!("a plugin may not set the {lower} header"));
    let auth = Auth::Header {
        name: name.into(),
        secret: "api-key".into(),
    };
    let reason = denied(http(with_auth(base, auth)).await, "may not set");
    assert_eq!(reason, format!("auth may not set the {lower} header"));
}

#[tokio::test]
async fn the_daemons_send_may_write_with_a_body_but_never_override_its_method_or_path() {
    let server = TestServer::start().await;
    let services = services(loopback());
    let base = server.url("/ok");

    // The send writes, with a body, and the host adds the credential.
    let send = services.begin_send();
    for method in WRITES {
        let mut req = with_auth(
            &base,
            Auth::Bearer {
                secret: "token".into(),
            },
        );
        req.method = method;
        req.body = Some(b"a note".to_vec());
        assert_eq!(ok(send.http(req).await).status, 200);
        let headers = server.last_headers();
        assert_eq!(headers["authorization"], format!("Bearer {TOKEN}").as_str());
        assert_eq!(headers["content-length"], "6");
    }
    assert_eq!(server.methods(), ["POST", "PUT", "PATCH", "DELETE"]);
    // A body is still at most the policy's.
    let mut req = request(HttpMethod::Post, &base);
    req.body = Some(vec![0; MIB + 1]);
    denied(send.http(req).await, "larger than");

    // A method override, in the send and in every call, in either
    // spelling, as a header or as the one `auth` fills: the method checked
    // and shown would not be the one done.
    for name in both_spellings(&METHOD_OVERRIDES) {
        refuses_header(|req| send.http(req), &base, &name).await;
        for purpose in every_call_purpose() {
            let call = services.begin_call(purpose);
            refuses_header(|req| call.http(req), &base, &name).await;
        }
    }

    // A path override in the send, which writes, the same ways: the path
    // approved would not be the one acted on.
    for name in both_spellings(&PATH_OVERRIDES) {
        refuses_header(|req| send.http(req), &base, &name).await;
    }
    assert_eq!(
        server.requests(),
        4,
        "no refused request reached the server"
    );
}

/// Every purpose `begin_call` takes. A purpose added later must be listed
/// here: the match below has no catch-all arm, so it does not compile until
/// it is.
fn every_call_purpose() -> [CallPurpose; 3] {
    let all = [CallPurpose::Sync, CallPurpose::Plan, CallPurpose::Complete];
    for (place, purpose) in all.into_iter().enumerate() {
        let listed = match purpose {
            CallPurpose::Sync => 0,
            CallPurpose::Plan => 1,
            CallPurpose::Complete => 2,
        };
        assert_eq!(listed, place);
    }
    all
}

#[tokio::test]
async fn no_call_a_plugin_is_given_may_write_or_send_a_body() {
    // A runtime's calls take a `CallHandle`, which `begin_call` alone makes;
    // only `begin_send` makes a handle that writes, and no call takes it.
    let server = TestServer::start().await;
    let services = services(loopback());
    let base = server.url("/ok");
    for purpose in every_call_purpose() {
        let call = services.begin_call(purpose);
        for method in WRITES {
            denied(call.http(request(method, &base)).await, "only GET and HEAD");
        }
        let mut req = get(&base);
        req.body = Some(b"a note".to_vec());
        denied(call.http(req).await, "body");
    }
    server.assert_untouched();
}

/// A secret source that counts what it is asked, and has nothing.
#[derive(Default)]
struct Counted(AtomicUsize);

#[async_trait::async_trait]
impl SecretSource for Counted {
    async fn get(&self, _plugin: &PluginId, _key: &str) -> Result<Option<Secret>, SecretError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
}

#[test]
fn check_request_names_host_and_path_and_refuses_what_a_send_would() {
    // `api.example.com` is declared, and `api-key` may be sent there;
    // `token` may not.
    let mut m = manifest();
    m.hosts_mut_for_test().push("api.example.com".into());
    for secret in m
        .secrets_mut_for_test()
        .iter_mut()
        .filter(|s| s.key == "api-key")
    {
        secret.hosts.push("api.example.com".into());
    }
    let asked = Arc::new(Counted::default());
    let services = HostServices::new(&m, asked.clone(), HttpPolicy::default()).unwrap();
    let post = |url: &str| {
        HttpRequest::post(url)
            .with_headers(vec![("Content-Type".into(), "application/json".into())])
            .with_body(Some(b"{}".to_vec()))
            .with_auth(Some(Auth::Bearer {
                secret: "api-key".into(),
            }))
    };

    let target = |host: &str, path: &str| PlannedTarget {
        host: host.into(),
        path: path.into(),
    };
    assert_eq!(
        services.check_request(&post("https://api.example.com/repos/x?y=1")),
        Ok(target("api.example.com", "/repos/x?y=1"))
    );
    // The scheme's port is not shown; a path without a query has none.
    assert_eq!(
        services.check_request(&post("https://api.example.com:443/repos/x")),
        Ok(target("api.example.com", "/repos/x"))
    );

    let with = |change: &dyn Fn(&mut HttpRequest)| {
        let mut req = post("https://api.example.com/repos/x");
        change(&mut req);
        services.check_request(&req)
    };
    for (result, needle) in [
        (
            with(&|r| r.url = "https://elsewhere.invalid/x".into()),
            "not declared",
        ),
        (
            with(&|r| r.url = "http://api.example.com/x".into()),
            "only https",
        ),
        (
            with(&|r| r.url = "https://api.example.com:8443/x".into()),
            "port 8443",
        ),
        (
            with(&|r| r.headers.push(("Cookie".into(), "session=1".into()))),
            "may not set the cookie header",
        ),
        (
            with(&|r| r.headers.push(("X-Rewrite-URL".into(), "/other".into()))),
            "may not set the x-rewrite-url header",
        ),
        (
            with(&|r| {
                r.headers
                    .push(("X-HTTP-Method-Override".into(), "DELETE".into()))
            }),
            "may not set the x-http-method-override header",
        ),
        (
            with(&|r| {
                r.auth = Some(Auth::Bearer {
                    secret: "token".into(),
                })
            }),
            "not allowed for host",
        ),
        (with(&|r| r.body = Some(vec![0; MIB + 1])), "larger than"),
    ] {
        match result {
            Err(HttpError::Denied { reason }) => {
                assert!(
                    reason.contains(needle),
                    "{reason:?} does not say {needle:?}"
                )
            }
            other => panic!("expected Denied saying {needle:?}, got {other:?}"),
        }
    }
    // A body of exactly the policy's limit passes.
    assert!(with(&|r| r.body = Some(vec![0; MIB])).is_ok());
    // Nothing was resolved; nothing could be sent, since the check does
    // not wait on anything.
    assert_eq!(asked.0.load(Ordering::SeqCst), 0, "a secret was resolved");

    // Under the loopback exemption a port that is not the scheme's is shown.
    let loop_services = HostServices::new(&m, asked.clone(), loopback()).unwrap();
    assert_eq!(
        loop_services.check_request(&post("http://127.0.0.1:8080/a?b=1")),
        Ok(target("127.0.0.1:8080", "/a?b=1"))
    );
    assert_eq!(asked.0.load(Ordering::SeqCst), 0, "a secret was resolved");
}

/// The rule "refused at the proposal and again at the send", held by a
/// test at both layers: each request below is refused by `check_request`,
/// which is asked as a plan is proposed, and by the daemon's send, with
/// the same reason, under the default policy. No secret is resolved and
/// the server sees no connection.
#[tokio::test]
async fn what_the_proposal_refuses_the_send_refuses_too() {
    let server = TestServer::start().await;
    let port = server.port;
    // `nowhere` is declared with no host: a secret only a command is given.
    let mut m = manifest();
    let mut nowhere = m.secrets()[0].clone();
    nowhere.key = "nowhere".into();
    nowhere.hosts.clear();
    m.secrets_mut_for_test().push(nowhere);
    let asked = Arc::new(Counted::default());
    let services = Arc::new(HostServices::new(&m, asked.clone(), HttpPolicy::default()).unwrap());
    let bearer = |secret: &str| {
        Some(Auth::Bearer {
            secret: secret.into(),
        })
    };
    let post = || {
        HttpRequest::post("https://fixture.invalid/x")
            .with_headers(vec![("Content-Type".into(), "application/json".into())])
            .with_body(Some(b"{}".to_vec()))
            .with_auth(bearer("api-key"))
    };
    assert!(services.check_request(&post()).is_ok());

    let at_server = format!("https://127.0.0.1:{port}/x");
    let plain = format!("http://127.0.0.1:{port}/x");
    type Change<'a> = Box<dyn Fn(&mut HttpRequest) + 'a>;
    let url = |to: &str| -> Change<'_> {
        let to = to.to_owned();
        Box::new(move |r| r.url = to.clone())
    };
    let header = |name: &'static str, value: &'static str| -> Change<'static> {
        Box::new(move |r| r.headers.push((name.into(), value.into())))
    };
    let refused: Vec<(&str, Change<'_>, &str)> = vec![
        (
            "an undeclared host",
            url("https://elsewhere.invalid/x"),
            "host \"elsewhere.invalid\" is not declared in the plugin manifest",
        ),
        (
            "http",
            url("http://fixture.invalid/x"),
            "only https URLs are allowed, not http",
        ),
        (
            "http to the server's own address",
            url(&plain),
            "only https URLs are allowed, not http",
        ),
        (
            "an IP literal",
            url(&at_server),
            "IP address hosts are not allowed",
        ),
        (
            "an IP literal in another spelling",
            url("https://2130706433/x"),
            "IP address hosts are not allowed",
        ),
        (
            "a user name",
            url("https://someone@fixture.invalid/x"),
            "a URL may not carry a user name or password",
        ),
        (
            "a port",
            url("https://fixture.invalid:8443/x"),
            "port 8443 is not allowed; only 443",
        ),
        (
            "Cookie",
            header("Cookie", "session=1"),
            "a plugin may not set the cookie header",
        ),
        (
            "Host",
            header("Host", "elsewhere.invalid"),
            "a plugin may not set the host header",
        ),
        (
            "Authorization",
            header("Authorization", "Bearer plugin-made"),
            "a plugin may not set the authorization header",
        ),
        (
            "Content-Length",
            header("Content-Length", "2"),
            "a plugin may not set the content-length header",
        ),
        (
            "an undeclared credential key",
            Box::new(|r| r.auth = bearer("no-such-key")),
            "secret \"no-such-key\" is not declared in the plugin manifest",
        ),
        (
            "a key allowed nowhere",
            Box::new(|r| r.auth = bearer("nowhere")),
            "secret \"nowhere\" is not allowed in any request",
        ),
        (
            "a key not allowed for the host",
            Box::new(|r| r.auth = bearer("token")),
            "secret \"token\" is not allowed for host \"other.invalid\"",
        ),
    ];
    for (what, change, reason) in refused {
        let mut req = post();
        if what == "a key not allowed for the host" {
            req.url = "https://other.invalid/x".into();
        }
        change(&mut req);
        let want = Err(HttpError::Denied {
            reason: reason.into(),
        });
        assert_eq!(
            services.check_request(&req).map(|_| ()),
            want,
            "{what}: at the proposal"
        );
        assert_eq!(
            services.begin_send().http(req).await.map(|_| ()),
            want,
            "{what}: at the send"
        );
    }
    // The send only: a declared name whose every address is private. The
    // proposal resolves nothing, so it cannot refuse it; the send does, as
    // the name is resolved, before any connection.
    let mut req = post();
    req.url = "https://localhost/x".into();
    req.auth = None;
    assert!(services.check_request(&req).is_ok());
    denied(services.begin_send().http(req).await, "resolves only to");

    assert_eq!(asked.0.load(Ordering::SeqCst), 0, "a secret was resolved");
    server.assert_untouched();
}

#[test]
fn a_call_handle_shows_its_purpose_alone() {
    let call = services(loopback()).begin_call(CallPurpose::Plan);
    let shown = format!("{call:?}");
    assert!(shown.contains("purpose: Plan,"), "{shown}");
}

#[tokio::test]
async fn http_batch_runs_concurrently_respects_budget_and_preserves_order() {
    use axum::{extract::State as AxumState, routing::get, Router};
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Barrier;

    #[derive(Clone)]
    struct BatchState {
        in_flight: Arc<AtomicUsize>,
        max_seen: Arc<AtomicUsize>,
        barrier: Arc<Barrier>,
    }

    let state = BatchState {
        in_flight: Arc::new(AtomicUsize::new(0)),
        max_seen: Arc::new(AtomicUsize::new(0)),
        barrier: Arc::new(Barrier::new(4)),
    };
    let app = Router::new()
        .route(
            "/item/{idx}",
            get(
                |axum::extract::Path(idx): axum::extract::Path<usize>,
                 AxumState(st): AxumState<BatchState>| async move {
                    let cur = st.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    st.max_seen.fetch_max(cur, Ordering::SeqCst);
                    st.barrier.wait().await;
                    st.in_flight.fetch_sub(1, Ordering::SeqCst);
                    format!("resp-{idx}")
                },
            ),
        )
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let svc = services(HttpPolicy {
        allow_insecure_loopback: true,
        max_requests_per_call: 6,
        ..HttpPolicy::default()
    });
    let call = svc.begin_call(CallPurpose::Sync);

    // 4 concurrent requests inside one http_batch call: barrier deadlocks unless >= 4 run concurrently.
    let reqs = (0..4)
        .map(|i| HttpRequest::get(format!("http://127.0.0.1:{port}/item/{i}")))
        .collect();
    let answers = tokio::time::timeout(Duration::from_secs(5), call.http_batch(reqs))
        .await
        .expect("http_batch should execute barrier requests concurrently");
    assert_eq!(answers.len(), 4);
    assert!(state.max_seen.load(Ordering::SeqCst) >= 4);
    for (i, ans) in answers.into_iter().enumerate() {
        let resp = ans.unwrap();
        assert_eq!(String::from_utf8_lossy(&resp.body), format!("resp-{i}"));
    }

    // Budget had 6 requests and 4 were used: a batch of 3 gets 2 ok and 1 denied in order.
    let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port2 = listener2.local_addr().unwrap().port();
    let app2 = Router::new().route("/{idx}", get(|| async { "ok" }));
    tokio::spawn(async move { axum::serve(listener2, app2).await.unwrap() });
    let next = (0..3)
        .map(|i| HttpRequest::get(format!("http://127.0.0.1:{port2}/{i}")))
        .collect();
    let rest = call.http_batch(next).await;
    assert_eq!(rest.len(), 3);
    assert_eq!(rest.iter().filter(|r| r.is_ok()).count(), 2);
    assert!(matches!(
        rest.iter().find(|r| r.is_err()),
        Some(Err(HttpError::Denied { reason })) if reason.contains("more than 6")
    ));

    // Over MAX_BATCH_REQUESTS is refused without hitting the server.
    let too_many = (0..=smithagents_plugin_protocol::MAX_BATCH_REQUESTS)
        .map(|i| HttpRequest::get(format!("http://127.0.0.1:{port2}/{i}")))
        .collect();
    let denied_all = call.http_batch(too_many).await;
    assert_eq!(
        denied_all.len(),
        smithagents_plugin_protocol::MAX_BATCH_REQUESTS + 1
    );
    assert!(denied_all
        .iter()
        .all(|r| matches!(r, Err(HttpError::Denied { .. }))));

    // Cancellation aborts an in-flight batch.
    let cancel_call = svc.begin_call(CallPurpose::Sync);
    cancel_call.cancel();
    let cancelled = cancel_call
        .http_batch(vec![HttpRequest::get(format!(
            "http://127.0.0.1:{port2}/0"
        ))])
        .await;
    assert!(matches!(
        cancelled.as_slice(),
        [Err(HttpError::Transport { .. })]
    ));
}

#[tokio::test]
async fn auth_headers_and_sigv4_inject_mask_and_reject_collisions() {
    use axum::{extract::Request as AxumRequest, response::IntoResponse, Router};
    use smithagents_plugin_protocol::HeaderAuth;

    let app = Router::new().fallback(|req: AxumRequest| async move {
        let h1 = req
            .headers()
            .get("x-tenant-id")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let h2 = req
            .headers()
            .get("x-api-key")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let auth = req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let sec_tok = req
            .headers()
            .get("x-amz-security-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let sig = auth
            .split("Signature=")
            .nth(1)
            .unwrap_or("")
            .to_string();
        let body = format!(
            "h1={h1} h2={h2} auth={auth} sig={sig} tok={sec_tok} ak={TOKEN} sk={API_KEY} st={PASSWORD}"
        );
        ([("x-echo-auth", auth), ("x-echo-key", h2)], body).into_response()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let svc = services(loopback());
    let call = svc.begin_call(CallPurpose::Sync);

    // Auth::Headers injects multiple headers and masks all values.
    let multi =
        HttpRequest::get(format!("http://127.0.0.1:{port}/multi")).with_auth(Some(Auth::Headers {
            headers: vec![
                HeaderAuth::new("X-Tenant-Id", "token"),
                HeaderAuth::new("X-Api-Key", "api-key"),
            ],
        }));
    let resp = call.http(multi).await.unwrap();
    let body = String::from_utf8_lossy(&resp.body);
    assert!(!body.contains(TOKEN), "{body}");
    assert!(!body.contains(API_KEY), "{body}");
    assert!(body.contains("h1=[secret] h2=[secret]"), "{body}");
    assert_eq!(resp.header("x-echo-key"), Some("[secret]"));

    // Auth::Headers rejects >4 headers, duplicates, and header collisions.
    let too_many =
        HttpRequest::get(format!("http://127.0.0.1:{port}/x")).with_auth(Some(Auth::Headers {
            headers: (0..5)
                .map(|i| HeaderAuth::new(format!("X-H-{i}"), "token"))
                .collect(),
        }));
    denied(call.http(too_many).await, "1 to 4");

    let dupes =
        HttpRequest::get(format!("http://127.0.0.1:{port}/x")).with_auth(Some(Auth::Headers {
            headers: vec![
                HeaderAuth::new("X-Dup", "token"),
                HeaderAuth::new("x-dup", "api-key"),
            ],
        }));
    denied(call.http(dupes).await, "duplicate auth header");

    let collision = HttpRequest::get(format!("http://127.0.0.1:{port}/x"))
        .with_headers(vec![("X-Tenant-Id".into(), "forged".into())])
        .with_auth(Some(Auth::Headers {
            headers: vec![HeaderAuth::new("x-tenant-id", "token")],
        }));
    denied(call.http(collision).await, "credential fills");

    // Auth::AwsSigV4 signs request, sends x-amz-date & x-amz-security-token, and masks all credentials & signature.
    let sigv4 =
        HttpRequest::get(format!("http://127.0.0.1:{port}/aws")).with_auth(Some(Auth::AwsSigV4 {
            access_key_secret: "token".into(),
            secret_key_secret: "api-key".into(),
            session_token_secret: Some("password".into()),
            region: "us-east-1".into(),
            service: "ce".into(),
        }));
    let resp = call.http(sigv4).await.unwrap();
    let body = String::from_utf8_lossy(&resp.body);
    assert!(!body.contains(TOKEN), "access key leaked: {body}");
    assert!(!body.contains(API_KEY), "secret key leaked: {body}");
    assert!(!body.contains(PASSWORD), "session token leaked: {body}");
    assert!(!body.contains("Signature="), "raw Signature leaked: {body}");
    assert!(body.contains("auth=[secret]"), "{body}");
    assert_eq!(resp.header("x-echo-auth"), Some("[secret]"));

    let sigv4_collide = HttpRequest::get(format!("http://127.0.0.1:{port}/aws"))
        .with_headers(vec![("X-Amz-Date".into(), "20200101T000000Z".into())])
        .with_auth(Some(Auth::AwsSigV4 {
            access_key_secret: "token".into(),
            secret_key_secret: "api-key".into(),
            session_token_secret: None,
            region: "us-east-1".into(),
            service: "ce".into(),
        }));
    denied(call.http(sigv4_collide).await, "credential fills");
}

#[tokio::test]
async fn sync_post_allows_declared_prefix_and_targets_but_blocks_traversal() {
    let manifest_toml = r#"
id = "sync-post-test"
name = "SyncPost"
version = "0.1.0"
contract = 3
host = "in-process"
hosts = ["api.example.com"]

[[sync_post]]
host = "api.example.com"
path_prefix = "/v1/query"
allowed_targets = ["CE.GetCost"]
"#;
    let m = Manifest::parse(manifest_toml).unwrap();
    let server = TestServer::start().await;
    let svc = Arc::new(
        HostServices::new(&m, Arc::new(StaticSecrets(HashMap::new())), loopback()).unwrap(),
    );
    let sync = svc.begin_call(CallPurpose::Sync);

    // Allowed prefix + allowed X-Amz-Target + JSON body succeeds during Sync.
    let ok_req = HttpRequest::post(server.url("/v1/query/items"))
        .with_headers(vec![("X-Amz-Target".into(), "CE.GetCost".into())])
        .with_body(Some(br#"{"q":1}"#.to_vec()));
    let resp = sync.http(ok_req).await.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(server.requests(), 1);

    // Segment boundary enforced (/v1/query-evil must fail).
    denied(
        sync.http(
            HttpRequest::post(server.url("/v1/query-evil"))
                .with_headers(vec![("X-Amz-Target".into(), "CE.GetCost".into())]),
        )
        .await,
        "POST is not allowed",
    );

    // Traversal variants must be rejected before leaving host.
    for bad_path in [
        "/v1/query/../admin",
        "/v1/query/%2e%2e/admin",
        "/v1/query%2fadmin",
        "/v1/query/%5cadmin",
    ] {
        denied(
            sync.http(
                HttpRequest::post(server.url(bad_path))
                    .with_headers(vec![("X-Amz-Target".into(), "CE.GetCost".into())]),
            )
            .await,
            "traversal",
        );
    }

    // Wrong or missing X-Amz-Target is denied.
    denied(
        sync.http(
            HttpRequest::post(server.url("/v1/query"))
                .with_headers(vec![("X-Amz-Target".into(), "CE.DeleteAll".into())]),
        )
        .await,
        "POST is not allowed",
    );
    denied(
        sync.http(HttpRequest::post(server.url("/v1/query"))).await,
        "POST is not allowed",
    );

    // [[sync_post]] never unlocks POST during Plan calls.
    let plan = svc.begin_call(CallPurpose::Plan);
    denied(
        plan.http(
            HttpRequest::post(server.url("/v1/query"))
                .with_headers(vec![("X-Amz-Target".into(), "CE.GetCost".into())]),
        )
        .await,
        "POST is not allowed while planning",
    );

    // Server saw ONLY the single allowed POST.
    assert_eq!(server.requests(), 1);
}
