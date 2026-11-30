//! The daemon's send masks what the host added for the credential in the
//! answer, before anything is given it; a plugin's own call does not.
//!
//! Nothing here leaves the machine: every request goes to a local axum
//! server at `http://127.0.0.1:<port>` through `allow_insecure_loopback`.
//! The server is a service that echoes what it was sent: the credential's
//! header, whole and without its scheme word, and the made-up user and
//! password, in a body that is not UTF-8 and in two headers of its answer.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Router;
use base64::{engine::general_purpose::STANDARD, Engine};
use smithagents_plugin_host::{CallPurpose, HostServices, HttpPolicy, StaticSecrets};
use smithagents_plugin_protocol::{Auth, HttpMethod, HttpRequest, HttpResponse, Manifest};

const TOKEN: &str = "tok-5ecret-value-1";
const USER: &str = "usr-5ecret-value-2";
const PASSWORD: &str = "pw-5ecret-value-3";
const API_KEY: &str = "key-5ecret-value-4";
/// Seven bytes: too short to be masked on its own.
const SHORT: &str = "7-bytes";

const MANIFEST: &str = r#"
id = "test-plug"
name = "Test plugin"
version = "0.1.0"
contract = 2
host = "in-process"
hosts = ["fixture.invalid"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["fixture.invalid"]

[[secrets]]
key = "short"
label = "Short token"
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
hosts = ["fixture.invalid"]
"#;

fn services() -> Arc<HostServices> {
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let values: HashMap<(String, String), String> = [
        ("token", TOKEN),
        ("short", SHORT),
        ("user", USER),
        ("password", PASSWORD),
        ("api-key", API_KEY),
    ]
    .into_iter()
    .map(|(key, value)| (("test-plug".into(), key.into()), value.into()))
    .collect();
    let policy = HttpPolicy {
        allow_insecure_loopback: true,
        ..HttpPolicy::default()
    };
    Arc::new(HostServices::new(&manifest, Arc::new(StaticSecrets(values)), policy).unwrap())
}

/// The credential header the request carried: `Authorization`, else
/// `X-Api-Key`.
fn credential(req: &Request) -> String {
    let headers = req.headers();
    let value = headers
        .get("authorization")
        .or_else(|| headers.get("x-api-key"))
        .map(|value| value.as_bytes().to_vec())
        .unwrap_or_default();
    String::from_utf8(value).unwrap()
}

/// `/echo` answers 200, `/refused` 401, each echoing what it was sent.
async fn echo(req: Request) -> Response {
    let whole = credential(&req);
    let after = whole
        .split_once(' ')
        .map_or(whole.as_str(), |(_, rest)| rest);
    let mut body = vec![0xff, 0xfe];
    body.extend_from_slice(
        format!("whole={whole}; token={after}; user={USER}; password={PASSWORD}; end").as_bytes(),
    );
    body.push(0xff);
    let status = match req.uri().path() {
        "/refused" => StatusCode::UNAUTHORIZED,
        _ => StatusCode::OK,
    };
    let headers = [("x-echo", whole.clone()), ("x-token", after.to_owned())];
    (status, headers, body).into_response()
}

async fn server() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().fallback(echo);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

fn post(port: u16, path: &str, auth: Auth) -> HttpRequest {
    HttpRequest {
        method: HttpMethod::Post,
        url: format!("http://127.0.0.1:{port}{path}"),
        headers: Vec::new(),
        body: Some(b"a note".to_vec()),
        auth: Some(auth),
    }
}

/// The body the server answers with, its four echoes as given.
fn body(whole: &str, token: &str, user: &str, password: &str) -> Vec<u8> {
    let mut body = vec![0xff, 0xfe];
    body.extend_from_slice(
        format!("whole={whole}; token={token}; user={user}; password={password}; end").as_bytes(),
    );
    body.push(0xff);
    body
}

fn echoes(answer: &HttpResponse) -> (Option<&str>, Option<&str>) {
    (answer.header("x-echo"), answer.header("x-token"))
}

#[tokio::test]
async fn the_send_masks_what_the_host_added_in_the_body_and_the_headers() {
    let port = server().await;
    let send = services().begin_send();

    // A bearer token: the whole header and the token alone.
    let answer = send
        .http(post(
            port,
            "/echo",
            Auth::Bearer {
                secret: "token".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, body("[secret]", "[secret]", USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some("[secret]"), Some("[secret]")));

    // Basic: the whole header, the base64 alone, and each secret's own
    // value; with a 401, whose status is left as it came.
    let answer = send
        .http(post(
            port,
            "/refused",
            Auth::Basic {
                user_secret: "user".into(),
                password_secret: "password".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(answer.status, 401);
    assert_eq!(
        answer.body,
        body("[secret]", "[secret]", "[secret]", "[secret]")
    );
    assert_eq!(echoes(&answer), (Some("[secret]"), Some("[secret]")));

    // A named header: its value, which has no scheme word.
    let answer = send
        .http(post(
            port,
            "/echo",
            Auth::Header {
                name: "X-Api-Key".into(),
                secret: "api-key".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(answer.body, body("[secret]", "[secret]", USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some("[secret]"), Some("[secret]")));

    // Seven bytes: masked inside the whole header value, left on its own.
    let answer = send
        .http(post(
            port,
            "/echo",
            Auth::Bearer {
                secret: "short".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(answer.body, body("[secret]", SHORT, USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some("[secret]"), Some(SHORT)));
}

#[tokio::test]
async fn a_plugins_own_call_is_given_the_answer_as_it_came() {
    let port = server().await;
    let services = services();
    let get = |auth| HttpRequest {
        method: HttpMethod::Get,
        body: None,
        ..post(port, "/echo", auth)
    };
    let basic = format!("{USER}:{PASSWORD}");
    let basic = STANDARD.encode(basic);
    for purpose in [CallPurpose::Sync, CallPurpose::Plan, CallPurpose::Complete] {
        let call = services.begin_call(purpose);
        let answer = call
            .http(get(Auth::Bearer {
                secret: "token".into(),
            }))
            .await
            .unwrap();
        assert_eq!(
            answer.body,
            body(&format!("Bearer {TOKEN}"), TOKEN, USER, PASSWORD),
            "{purpose:?}"
        );
        let answer = call
            .http(get(Auth::Basic {
                user_secret: "user".into(),
                password_secret: "password".into(),
            }))
            .await
            .unwrap();
        assert_eq!(
            echoes(&answer),
            (
                Some(format!("Basic {basic}").as_str()),
                Some(basic.as_str())
            ),
            "{purpose:?}"
        );
    }
}
