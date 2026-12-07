//! Every answer the host hands on during an action is masked: the daemon's
//! send masks what the host added for the credential in the answer, before
//! anything is given it, and so does a plugin's own read while it plans an
//! action or reads its answers. A sync's answer to a request with a
//! credential is masked too, and one whose body came encoded is an error.
//!
//! Nothing here leaves the machine: every request goes to a local axum
//! server at `http://127.0.0.1:<port>` through `allow_insecure_loopback`.
//! The server is a service that echoes what it was sent: the credential's
//! header, whole and without its scheme word, and the made-up user and
//! password, in a body that is not UTF-8 and in two headers of its answer.
//! It records the headers of each request as they came.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use base64::{engine::general_purpose::STANDARD, Engine};
use smithagents_plugin_host::{CallPurpose, HostServices, HttpPolicy, StaticSecrets};
use smithagents_plugin_protocol::{Auth, HttpError, HttpRequest, HttpResponse, Manifest};

/// The reason a sync's answer with an encoded body is refused.
const ENCODED: &str =
    "the answer to a read with a credential was encoded, so the host could not mask it";
const TOKEN: &str = "tok-5ecret-value-1";
const USER: &str = "usr-5ecret-value-2";
const PASSWORD: &str = "pw-5ecret-value-3";
const API_KEY: &str = "key-5ecret-value-4";
/// Seven bytes: too short to be masked on its own.
const SHORT: &str = "7-bytes";
/// Three bytes: masked as a named header's whole value, and inside
/// `Bearer xyz`, never alone.
const TINY: &str = "xyz";
/// No header can carry it: it holds a line break.
const NOT_A_HEADER: &str = "bad-5ecret\nvalue";
/// A named header's value written with a scheme word of its own.
const WITH_SCHEME: &str = "token sch-5ecret-value-5";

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

[[secrets]]
key = "tiny"
label = "Three bytes"
hosts = ["fixture.invalid"]

[[secrets]]
key = "empty"
label = "Empty"
hosts = ["fixture.invalid"]

[[secrets]]
key = "bad"
label = "No header value"
hosts = ["fixture.invalid"]

[[secrets]]
key = "scheme"
label = "With a scheme word"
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
        ("tiny", TINY),
        ("empty", ""),
        ("bad", NOT_A_HEADER),
        ("scheme", WITH_SCHEME),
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

/// The headers of each request the server received, in order, as they
/// came.
type Received = Arc<Mutex<Vec<HeaderMap>>>;

/// `/echo` answers 200, `/refused` 401, each echoing what it was sent;
/// `/gzip`, `/zstd`, and `/identity` answer 200 so too, saying that
/// `Content-Encoding` (the body is not encoded all the same).
async fn echo(State(received): State<Received>, req: Request) -> Response {
    received.lock().unwrap().push(req.headers().clone());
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
    let mut headers = HeaderMap::new();
    headers.insert("x-echo", HeaderValue::from_str(&whole).unwrap());
    headers.insert("x-token", HeaderValue::from_str(after).unwrap());
    if let Some(encoding) = req.uri().path().strip_prefix('/') {
        if matches!(encoding, "gzip" | "zstd" | "identity") {
            headers.insert("content-encoding", HeaderValue::from_str(encoding).unwrap());
        }
    }
    (status, headers, body).into_response()
}

/// The echoing server, on a port of its own.
struct Server {
    port: u16,
    received: Received,
}

impl Server {
    /// How many requests came.
    fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }

    /// The header `name` of the last request, its bytes as they came.
    fn last(&self, name: &str) -> Option<Vec<u8>> {
        let received = self.received.lock().unwrap();
        let headers = received.last().expect("a request came");
        headers.get(name).map(|value| value.as_bytes().to_vec())
    }
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Received::default();
    let app = Router::new()
        .fallback(echo)
        .with_state(Arc::clone(&received));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { port, received }
}

fn post(port: u16, path: &str, auth: Auth) -> HttpRequest {
    HttpRequest::post(format!("http://127.0.0.1:{port}{path}"))
        .with_body(Some(b"a note".to_vec()))
        .with_auth(Some(auth))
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
    let port = server().await.port;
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

    // A named header of three bytes: its whole value is the credential,
    // masked at any length, in the body and in a header of the answer.
    let named = |secret: &str| Auth::Header {
        name: "X-Api-Key".into(),
        secret: secret.into(),
    };
    let answer = send.http(post(port, "/echo", named("tiny"))).await.unwrap();
    assert_eq!(answer.body, body("[secret]", "[secret]", USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some("[secret]"), Some("[secret]")));

    // A token of three bytes: the whole `Bearer xyz` is masked, the bare
    // token alone is not.
    let answer = send
        .http(post(
            port,
            "/echo",
            Auth::Bearer {
                secret: "tiny".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(answer.body, body("[secret]", TINY, USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some("[secret]"), Some(TINY)));

    // An empty named header masks nothing, and the answer comes back.
    let answer = send
        .http(post(port, "/echo", named("empty")))
        .await
        .unwrap();
    assert_eq!(answer.body, body("", "", USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some(""), Some("")));
}

#[tokio::test]
async fn every_authenticated_read_is_masked_including_sync() {
    let server = server().await;
    let port = server.port;
    let services = services();
    let get =
        |auth| HttpRequest::get(format!("http://127.0.0.1:{port}/echo")).with_auth(Some(auth));
    let bearer = || Auth::Bearer {
        secret: "token".into(),
    };
    let basic_auth = || Auth::Basic {
        user_secret: "user".into(),
        password_secret: "password".into(),
    };

    // Every call (Sync, Plan, Complete) sends `Accept-Encoding: identity`,
    // masks credentials in body and headers, and strips encoded bodies.
    for purpose in [CallPurpose::Sync, CallPurpose::Plan, CallPurpose::Complete] {
        let call = services.begin_call(purpose);
        let answer = call.http(get(bearer())).await.unwrap();
        assert_eq!(
            server.last("accept-encoding").as_deref(),
            Some(&b"identity"[..]),
            "{purpose:?}"
        );
        assert_eq!(
            answer.body,
            body("[secret]", "[secret]", USER, PASSWORD),
            "{purpose:?}"
        );
        assert_eq!(
            echoes(&answer),
            (Some("[secret]"), Some("[secret]")),
            "{purpose:?}"
        );
        let answer = call.http(get(basic_auth())).await.unwrap();
        assert_eq!(
            answer.body,
            body("[secret]", "[secret]", "[secret]", "[secret]"),
            "{purpose:?}"
        );
        assert_eq!(
            echoes(&answer),
            (Some("[secret]"), Some("[secret]")),
            "{purpose:?}"
        );
        // A named header of three bytes: masked at any length.
        let named = Auth::Header {
            name: "X-Api-Key".into(),
            secret: "tiny".into(),
        };
        let answer = call.http(get(named)).await.unwrap();
        assert_eq!(
            answer.body,
            body("[secret]", "[secret]", USER, PASSWORD),
            "{purpose:?}"
        );
        // Answers that say they are encoded: for a plan and a completion,
        // headers masked and no body; for a sync, an error.
        for enc in ["gzip", "zstd"] {
            let encoded = HttpRequest::get(format!("http://127.0.0.1:{port}/{enc}"))
                .with_auth(Some(bearer()));
            let answer = call.http(encoded).await;
            if purpose == CallPurpose::Sync {
                // A sync is never handed an emptied page: an error instead.
                assert_eq!(answer, Err(denied(ENCODED)), "{enc}");
                continue;
            }
            let answer = answer.unwrap();
            assert!(
                answer.body.is_empty(),
                "{purpose:?} {enc}: {:?}",
                answer.body
            );
            assert_eq!(answer.header("content-encoding"), Some(enc));
            assert_eq!(
                echoes(&answer),
                (Some("[secret]"), Some("[secret]")),
                "{purpose:?} {enc}"
            );
        }
    }
}

/// A named header whose secret is written with a scheme word of its own
/// (`token <value>`): the value after its first blank is masked too.
#[tokio::test]
async fn a_named_headers_token_after_its_scheme_word_is_masked() {
    let port = server().await.port;
    let auth = Auth::Header {
        name: "Authorization".into(),
        secret: "scheme".into(),
    };
    let answer = services()
        .begin_send()
        .http(post(port, "/echo", auth))
        .await
        .unwrap();
    // The server echoes the whole value and what follows its first blank.
    assert_eq!(answer.body, body("[secret]", "[secret]", USER, PASSWORD));
    assert_eq!(echoes(&answer), (Some("[secret]"), Some("[secret]")));
}

/// Every request whose caller sets the header its credential fills is refused
/// (including `Sync`, `Plan`, `Complete`, and `Send`).
#[tokio::test]
async fn a_request_that_sets_the_header_its_credential_fills_is_refused() {
    let server = server().await;
    let services = services();
    let named = || Auth::Header {
        name: "X-Api-Key".into(),
        secret: "api-key".into(),
    };
    let mut req = post(server.port, "/echo", named());
    req.headers.push(("x-api-key".into(), "shown".into()));
    let refused = denied("a request may not set the x-api-key header that its credential fills");
    assert_eq!(services.check_request(&req), Err(refused.clone()));
    assert_eq!(
        services.begin_send().http(req.clone()).await,
        Err(refused.clone())
    );
    let mut get =
        HttpRequest::get(format!("http://127.0.0.1:{}/echo", server.port)).with_auth(Some(named()));
    get.headers.push(("x-api-key".into(), "shown".into()));
    for purpose in [CallPurpose::Sync, CallPurpose::Plan, CallPurpose::Complete] {
        let call = services.begin_call(purpose);
        assert_eq!(
            call.http(get.clone()).await,
            Err(refused.clone()),
            "{purpose:?}"
        );
    }
    assert_eq!(server.count(), 0);
    // The same header beside another credential is allowed.
    let mut other = post(
        server.port,
        "/echo",
        Auth::Bearer {
            secret: "token".into(),
        },
    );
    other.headers.push(("X-Api-Key".into(), "shown".into()));
    assert!(services.check_request(&other).is_ok());
}

/// `req` with one header of the plan's own, `name: gzip`.
fn with_header(mut req: HttpRequest, name: &str) -> HttpRequest {
    req.headers.push((name.into(), "gzip".into()));
    req
}

fn denied(reason: &str) -> HttpError {
    HttpError::Denied {
        reason: reason.into(),
    }
}

#[tokio::test]
async fn an_accept_encoding_is_refused_in_every_request() {
    let server = server().await;
    let services = services();
    let bearer = || Auth::Bearer {
        secret: "token".into(),
    };
    // Either spelling, named as the plan wrote it (in lower case).
    for name in ["Accept-Encoding", "accept_encoding"] {
        let req = with_header(post(server.port, "/echo", bearer()), name);
        let refused = denied(&format!(
            "a plugin may not set the {} header",
            name.to_ascii_lowercase()
        ));
        // At planning, and again before the send: nothing leaves.
        assert_eq!(services.check_request(&req), Err(refused.clone()), "{name}");
        assert_eq!(
            services.begin_send().http(req).await,
            Err(refused),
            "{name}"
        );
    }
    let filled = Auth::Header {
        name: "Accept-Encoding".into(),
        secret: "api-key".into(),
    };
    let req = post(server.port, "/echo", filled);
    let refused = denied("auth may not set the accept-encoding header");
    assert_eq!(services.check_request(&req), Err(refused.clone()));
    assert_eq!(services.begin_send().http(req).await, Err(refused));
    // Sync, Plan, and Complete calls are all refused if they set Accept-Encoding.
    for purpose in [CallPurpose::Sync, CallPurpose::Plan, CallPurpose::Complete] {
        let get = with_header(
            HttpRequest::get(format!("http://127.0.0.1:{}/echo", server.port))
                .with_auth(Some(bearer())),
            "Accept-Encoding",
        );
        assert_eq!(
            services.begin_call(purpose).http(get).await,
            Err(denied("a plugin may not set the accept-encoding header")),
            "{purpose:?}"
        );
    }
    assert_eq!(server.count(), 0);
}

#[tokio::test]
async fn every_request_asks_for_identity_and_strips_encoded_body_when_masked() {
    let server = server().await;
    let services = services();
    let send = services.begin_send();
    let bearer = || Auth::Bearer {
        secret: "token".into(),
    };
    // Answers that say they are encoded: headers masked, and no body.
    for enc in ["gzip", "zstd"] {
        let answer = send
            .http(post(server.port, &format!("/{enc}"), bearer()))
            .await
            .unwrap();
        assert_eq!(
            server.last("accept-encoding").as_deref(),
            Some(&b"identity"[..])
        );
        assert_eq!(answer.status, 200);
        assert!(answer.body.is_empty(), "{enc}: {:?}", answer.body);
        assert_eq!(answer.header("content-encoding"), Some(enc));
        assert_eq!(echoes(&answer), (Some("[secret]"), Some("[secret]")));
    }
    // One that says `identity`: its body, masked.
    let answer = send
        .http(post(server.port, "/identity", bearer()))
        .await
        .unwrap();
    assert_eq!(answer.body, body("[secret]", "[secret]", USER, PASSWORD));

    // A sync with auth also asks for identity, and an encoded answer is an
    // error, not an empty page.
    let get = HttpRequest::get(format!("http://127.0.0.1:{}/gzip", server.port))
        .with_auth(Some(bearer()));
    let answer = services.begin_call(CallPurpose::Sync).http(get).await;
    assert_eq!(
        server.last("accept-encoding").as_deref(),
        Some(&b"identity"[..])
    );
    assert_eq!(answer, Err(denied(ENCODED)));
}

#[tokio::test]
async fn a_send_and_a_call_deliver_the_same_credential() {
    let server = server().await;
    let services = services();
    let basic = STANDARD.encode(format!("{USER}:{PASSWORD}"));
    let cases = [
        (
            Auth::Bearer {
                secret: "token".into(),
            },
            "authorization",
            format!("Bearer {TOKEN}"),
        ),
        (
            Auth::Basic {
                user_secret: "user".into(),
                password_secret: "password".into(),
            },
            "authorization",
            format!("Basic {basic}"),
        ),
        (
            Auth::Header {
                name: "X-Api-Key".into(),
                secret: "api-key".into(),
            },
            "x-api-key",
            API_KEY.to_owned(),
        ),
    ];
    for (auth, header, want) in cases {
        services
            .begin_send()
            .http(post(server.port, "/echo", auth.clone()))
            .await
            .unwrap();
        let sent = server.last(header);
        let get = HttpRequest::get(format!("http://127.0.0.1:{}/echo", server.port))
            .with_auth(Some(auth));
        services
            .begin_call(CallPurpose::Sync)
            .http(get)
            .await
            .unwrap();
        let called = server.last(header);
        assert_eq!(sent, called, "{header}");
        assert_eq!(sent.as_deref(), Some(want.as_bytes()), "{header}");
    }
}

#[tokio::test]
async fn the_send_keeps_its_budget_and_refuses_a_secret_no_header_can_carry() {
    let server = server().await;
    let send = services().begin_send();
    let bearer = |secret: &str| Auth::Bearer {
        secret: secret.into(),
    };
    for n in 1..=50 {
        let answer = send.http(post(server.port, "/echo", bearer("token"))).await;
        assert_eq!(answer.map(|a| a.status), Ok(200), "request {n}");
    }
    assert_eq!(
        send.http(post(server.port, "/echo", bearer("token"))).await,
        Err(denied("more than 50 requests in one call"))
    );
    assert_eq!(server.count(), 50);

    // Refused with its key, never its value, and nothing sent.
    let refused = services()
        .begin_send()
        .http(post(server.port, "/echo", bearer("bad")))
        .await;
    assert_eq!(
        refused,
        Err(denied("secret \"bad\" is not a valid header value"))
    );
    assert_eq!(server.count(), 50);
}
