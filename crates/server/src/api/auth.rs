use super::*;

// ------------------------------------------------------------------ auth

/// Query string `token` is honored only for this path: browsers cannot set
/// headers on WebSocket upgrades.
pub(super) const EVENTS_PATH: &str = "/v1/events";
/// Zero-secret identity challenge endpoint on loopback only (`GET`).
pub(super) const IDENTIFY_PATH: &str = "/v1/identify";
pub(super) const IDENTIFY_NONCE_HEX_LEN: usize = 32;

#[derive(Clone)]
pub(super) struct AuthConfig {
    pub(super) token: Arc<str>,
    pub(super) allow_identify: bool,
}

#[derive(Deserialize)]
pub(super) struct TokenQuery {
    token: Option<String>,
}

/// Compares in constant time over the bytes; a length mismatch is simply
/// unauthorized (token length is not secret).
pub(super) fn token_matches(provided: &str, expected: &str) -> bool {
    provided.as_bytes().ct_eq(expected.as_bytes()).into()
}

/// Whether `req` carries the daemon's `token`: in its `Authorization:
/// Bearer` header or, for `/v1/events` without that header, in its `token`
/// query parameter. Compared in constant time. The one check every route
/// sits behind, and the HTTPS listener's test of a request.
pub fn carries_token<B>(req: &axum::http::Request<B>, token: &str) -> bool {
    let from_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let provided = match from_header {
        Some(t) => Some(t.to_owned()),
        None if req.uri().path() == EVENTS_PATH => {
            query::<TokenQuery>(req.uri()).ok().and_then(|q| q.token)
        }
        None => None,
    };
    provided.is_some_and(|t| token_matches(&t, token))
}

pub(super) async fn authenticate(
    State(auth): State<AuthConfig>,
    req: Request,
    next: Next,
) -> Response {
    if auth.allow_identify && req.method() == Method::GET && req.uri().path() == IDENTIFY_PATH {
        return next.run(req).await;
    }
    if carries_token(&req, &auth.token) {
        next.run(req).await
    } else {
        ApiError::unauthorized().into_response()
    }
}
