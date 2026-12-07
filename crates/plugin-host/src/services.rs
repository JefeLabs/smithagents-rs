//! What one plugin's calls reach: HTTP under the policy, secret injection and logging.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use arc_swap::ArcSwap;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures::stream::{self, StreamExt};
use hmac::{Hmac, Mac};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, AUTHORIZATION};
use sha2::{Digest, Sha256};
use smithagents_plugin_protocol::text::hidden;
use smithagents_plugin_protocol::{
    host_matches, normalise_host, Auth, HttpError, HttpMethod, HttpRequest, HttpResponse, LogLevel,
    Manifest, PluginId, SyncPostDecl, MAX_BATCH_REQUESTS, MAX_HEADER_AUTH,
};

use crate::http::{self, denied, HttpPolicy};
use crate::secrets::{Secret, SecretSource};

const MAX_LOG_BYTES: usize = 2 * 1024;
/// Lines one call may log; the rest are dropped, so a plugin cannot flood the
/// daemon's log.
const MAX_LOG_LINES: u64 = 100;
/// Concurrent HTTP requests allowed per `http_batch` call.
const MAX_BATCH_CONCURRENCY: usize = 8;
/// Transport error message when an in-flight call is cancelled on timeout or drop.
pub(crate) const CALL_CANCELLED: &str = "the plugin call was cancelled";

/// Why a call runs. It decides which HTTP methods the plugin may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPurpose {
    /// Reading for a sync: GET and HEAD only. An answer to a request with a
    /// credential is masked, as an action's is.
    Sync,
    /// Planning an action (contract 2): GET and HEAD only, and no body, as
    /// for a sync. What changes anything goes in the plan.
    Plan,
    /// Reading the answers to an action's requests (contract 2): GET and
    /// HEAD only, and no body, as for a sync.
    Complete,
}

impl CallPurpose {
    /// When the request was made, as a refusal names it.
    pub(crate) fn during(self) -> &'static str {
        match self {
            CallPurpose::Sync => "during a sync",
            CallPurpose::Plan => "while planning an action",
            CallPurpose::Complete => "while reading an action's answers",
        }
    }
}

/// The rules a request is checked by: a plugin's own call's, which only
/// reads, or the daemon's send of an approved plan, the only one that may
/// write. A [`CallHandle`] carries the first, a [`SendHandle`] the second,
/// and no runtime's call takes a [`SendHandle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rules {
    Call(CallPurpose),
    Send,
}

impl Rules {
    /// Whether the request is made during an action: the daemon's send, or
    /// a plugin's own read while it plans an action or reads its answers.
    /// Every answer the host hands on during an action is masked, and so is
    /// a sync's answer to a request with a credential ([`Call::http`]).
    pub(crate) fn of_an_action(self) -> bool {
        match self {
            Rules::Send | Rules::Call(CallPurpose::Plan | CallPurpose::Complete) => true,
            Rules::Call(CallPurpose::Sync) => false,
        }
    }
}

/// Where a planned request goes, as a person approving it is shown:
/// [`HostServices::check_request`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTarget {
    /// The host, with `:<port>` when the port is not its scheme's default
    /// (443 for `https`, 80 for `http`).
    pub host: String,
    /// The path, with `?<query>` when it has one.
    pub path: String,
}

impl PlannedTarget {
    fn of(url: &reqwest::Url) -> PlannedTarget {
        let host = url.host_str().unwrap_or_default();
        let host = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        };
        let path = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        };
        PlannedTarget { host, path }
    }
}

/// A request that passed every check but its call's budget, with what a
/// send needs from them.
struct Checked {
    target: http::Target,
    method: reqwest::Method,
    headers: HeaderMap,
}

#[derive(Debug, thiserror::Error)]
pub enum ServicesError {
    #[error("manifest host {0:?} is not a DNS name (a URL parser reads it as an IP address)")]
    BadHost(String),
    #[error("cannot build the HTTP client: {0}")]
    Client(String),
}

#[derive(Debug, Default, Clone)]
struct EffectiveHosts {
    declared: Vec<String>,
    from_settings: Vec<String>,
}

/// One plugin's host services, shared by all of its calls.
pub struct HostServices {
    plugin: PluginId,
    hosts: ArcSwap<EffectiveHosts>,
    hosts_from_settings: Vec<String>,
    allow_public_get: bool,
    sync_post: Vec<SyncPostDecl>,
    /// Each declared secret and the hosts it may be sent to.
    secret_hosts: HashMap<String, Vec<String>>,
    secrets: Arc<dyn SecretSource>,
    policy: HttpPolicy,
    client: reqwest::Client,
}

impl HostServices {
    pub fn new(
        manifest: &Manifest,
        secrets: Arc<dyn SecretSource>,
        policy: HttpPolicy,
    ) -> Result<HostServices, ServicesError> {
        // `Manifest::parse` refuses dotted quads; this also catches the spellings
        // a URL parser still reads as an address, such as `0x7f.0x0.0x0.0x1`.
        let declared = manifest
            .hosts()
            .iter()
            .map(|host| {
                if http::is_ip_host(host) {
                    Err(ServicesError::BadHost(host.clone()))
                } else {
                    Ok(host.to_ascii_lowercase())
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let client = http::client().map_err(|e| ServicesError::Client(e.to_string()))?;
        Ok(HostServices {
            plugin: manifest.id().clone(),
            hosts: ArcSwap::from_pointee(EffectiveHosts {
                declared,
                from_settings: Vec::new(),
            }),
            hosts_from_settings: manifest.hosts_from_settings().to_vec(),
            allow_public_get: manifest.allow_public_get(),
            sync_post: manifest.sync_post().to_vec(),
            secret_hosts: manifest
                .secrets()
                .iter()
                .map(|s| (s.key.clone(), s.hosts.clone()))
                .collect(),
            secrets,
            policy,
            client,
        })
    }

    /// Recomputes dynamic hosts bound via `hosts_from_settings` in the plugin
    /// manifest. Safe to call concurrently with active plugin calls.
    pub fn set_hosts_from_settings(&self, settings: &serde_json::Value) {
        if self.hosts_from_settings.is_empty() {
            return;
        }
        let mut parsed = Vec::new();
        let mut seen = HashSet::new();
        for key in &self.hosts_from_settings {
            let Some(val) = settings.get(key) else {
                continue;
            };
            match val {
                serde_json::Value::String(raw) => {
                    if let Some(host) = parse_setting_host(raw) {
                        if seen.insert(host.clone()) {
                            parsed.push(host);
                        }
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        if let Some(raw) = item.as_str() {
                            if let Some(host) = parse_setting_host(raw) {
                                if seen.insert(host.clone()) {
                                    parsed.push(host);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.hosts.rcu(|current| EffectiveHosts {
            declared: current.declared.clone(),
            from_settings: parsed.clone(),
        });
    }

    /// Starts one call with its own request budget.
    pub fn begin_call(self: &Arc<Self>, purpose: CallPurpose) -> CallHandle {
        CallHandle(self.call(Rules::Call(purpose)))
    }

    /// Starts the daemon's own send of an approved plan: the one handle
    /// whose requests may write and carry a body, with a call's request
    /// budget. No runtime's call takes it, so no plugin code runs under it.
    pub fn begin_send(self: &Arc<Self>) -> SendHandle {
        SendHandle(self.call(Rules::Send))
    }

    fn call(self: &Arc<Self>, rules: Rules) -> Arc<Call> {
        let (cancel_tx, _) = tokio::sync::watch::channel(false);
        Arc::new(Call {
            services: Arc::clone(self),
            rules,
            requests: AtomicU64::new(0),
            log_lines: AtomicU64::new(0),
            cancel_tx,
        })
    }

    /// The secret must be declared, and the request must go to one of its
    /// hosts. A secret with no hosts (one only the plugin's commands use) goes
    /// in no request at all. `host` is `None` only under the loopback
    /// exemption (tests), where any other declared secret may be sent.
    fn check_secret(&self, key: &str, host: Option<&str>) -> Result<(), HttpError> {
        let Some(allowed) = self.secret_hosts.get(key) else {
            return Err(denied(format!(
                "secret {key:?} is not declared in the plugin manifest"
            )));
        };
        if allowed.is_empty() {
            return Err(denied(format!(
                "secret {key:?} is not allowed in any request"
            )));
        }
        match host {
            Some(host) if !allowed.iter().any(|h| host_matches(h, host)) => Err(denied(format!(
                "secret {key:?} is not allowed for host {host:?}"
            ))),
            _ => Ok(()),
        }
    }

    async fn secret(&self, key: &str) -> Result<Secret, HttpError> {
        let missing = || HttpError::SecretMissing {
            key: key.to_string(),
        };
        match self.secrets.get(&self.plugin, key).await {
            Ok(Some(secret)) => Ok(secret),
            Ok(None) => Err(missing()),
            Err(err) => {
                tracing::warn!(
                    plugin = %self.plugin,
                    key,
                    error = %err,
                    "cannot resolve a plugin secret"
                );
                Err(missing())
            }
        }
    }

    /// The header `auth` asks for, with the secret values filled in by the
    /// host, and the [`Masks`] of what the host added, made from the very
    /// Every header resolved for `auth`, marked sensitive, and the masks for
    /// them and for the secrets they carry; secrets are read only after every
    /// policy check has passed, so the masks always describe what was sent.
    #[allow(clippy::too_many_arguments)]
    async fn credential(
        &self,
        auth: &Auth,
        host: Option<&str>,
        rules: Rules,
        method: &reqwest::Method,
        url: &reqwest::Url,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<(Vec<(HeaderName, HeaderValue)>, Masks), HttpError> {
        match auth {
            Auth::Bearer { secret } => {
                self.check_secret(secret, host)?;
                let value = self.secret(secret).await?;
                let header = sensitive(format!("Bearer {}", value.expose()), secret)?;
                let masks = Masks::of(&header, &[&value]);
                Ok((vec![(AUTHORIZATION, header)], masks))
            }
            Auth::Basic {
                user_secret,
                password_secret,
            } => {
                self.check_secret(user_secret, host)?;
                self.check_secret(password_secret, host)?;
                let user = self.secret(user_secret).await?;
                let password = self.secret(password_secret).await?;
                let pair = format!("{}:{}", user.expose(), password.expose());
                let header = sensitive(format!("Basic {}", STANDARD.encode(pair)), user_secret)?;
                let masks = Masks::of(&header, &[&user, &password]);
                Ok((vec![(AUTHORIZATION, header)], masks))
            }
            Auth::Header { name, secret } => {
                let name = http::auth_header_name(name, rules)?;
                self.check_secret(secret, host)?;
                let value = self.secret(secret).await?;
                let header = sensitive(value.expose().to_string(), secret)?;
                let masks = Masks::of(&header, &[&value]);
                Ok((vec![(name, header)], masks))
            }
            Auth::Headers { headers: specs } => self.credential_headers(specs, host, rules).await,
            Auth::AwsSigV4 {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
                region,
                service,
            } => {
                self.credential_sigv4(
                    access_key_secret,
                    secret_key_secret,
                    session_token_secret.as_deref(),
                    region,
                    service,
                    host,
                    method,
                    url,
                    headers,
                    body,
                )
                .await
            }
            _ => Err(HttpError::Denied {
                reason: "unsupported authentication method".into(),
            }),
        }
    }

    async fn credential_headers(
        &self,
        specs: &[smithagents_plugin_protocol::HeaderAuth],
        host: Option<&str>,
        rules: Rules,
    ) -> Result<(Vec<(HeaderName, HeaderValue)>, Masks), HttpError> {
        if specs.is_empty() || specs.len() > MAX_HEADER_AUTH {
            return Err(denied(format!(
                "Auth::Headers requires 1 to {MAX_HEADER_AUTH} headers"
            )));
        }
        let mut names = Vec::with_capacity(specs.len());
        let mut seen = HashSet::with_capacity(specs.len());
        for spec in specs {
            let name = http::auth_header_name(&spec.name, rules)?;
            if !seen.insert(name.clone()) {
                return Err(denied(format!("duplicate auth header {name}")));
            }
            self.check_secret(&spec.secret, host)?;
            names.push((name, spec.secret.as_str()));
        }
        let mut pairs = Vec::with_capacity(names.len());
        let mut resolved_secrets = Vec::with_capacity(names.len());
        for (name, key) in names {
            let secret = self.secret(key).await?;
            let value = sensitive(secret.expose().to_string(), key)?;
            pairs.push((name, value));
            resolved_secrets.push(secret);
        }
        let masks = Masks::sorted(
            pairs
                .iter()
                .flat_map(|(_, value)| {
                    let whole = value.as_bytes();
                    let after_scheme = whole
                        .iter()
                        .position(|b| *b == b' ')
                        .map(|blank| &whole[blank + 1..])
                        .filter(|part| part.len() >= MIN_MASKED_BYTES);
                    std::iter::once(whole).chain(after_scheme)
                })
                .chain(
                    resolved_secrets
                        .iter()
                        .map(|s| s.expose().as_bytes())
                        .filter(|s| s.len() >= MIN_MASKED_BYTES),
                ),
        );
        Ok((pairs, masks))
    }

    #[allow(clippy::too_many_arguments)]
    async fn credential_sigv4(
        &self,
        access_key_secret: &str,
        secret_key_secret: &str,
        session_token_secret: Option<&str>,
        region: &str,
        service: &str,
        host: Option<&str>,
        method: &reqwest::Method,
        url: &reqwest::Url,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<(Vec<(HeaderName, HeaderValue)>, Masks), HttpError> {
        validate_sigv4_scope(region, service)?;
        self.check_secret(access_key_secret, host)?;
        self.check_secret(secret_key_secret, host)?;
        if let Some(tok) = session_token_secret {
            self.check_secret(tok, host)?;
        }
        let access_key = self.secret(access_key_secret).await?;
        let secret_key = self.secret(secret_key_secret).await?;
        let session_token = match session_token_secret {
            Some(tok) => Some(self.secret(tok).await?),
            None => None,
        };
        let (signed_headers, signature) = sign_aws_sigv4(
            method,
            url,
            headers,
            body,
            access_key.expose(),
            secret_key.expose(),
            session_token.as_ref().map(Secret::expose),
            region,
            service,
            chrono::Utc::now(),
        )?;
        let mut mask_slices: Vec<&[u8]> = vec![
            signature.as_bytes(),
            access_key.expose().as_bytes(),
            secret_key.expose().as_bytes(),
        ];
        if let Some(tok) = &session_token {
            mask_slices.push(tok.expose().as_bytes());
        }
        let auth_val = signed_headers
            .iter()
            .find(|(n, _)| *n == AUTHORIZATION)
            .map(|(_, v)| v.as_bytes());
        let tok_val = signed_headers
            .iter()
            .find(|(n, _)| n.as_str() == "x-amz-security-token")
            .map(|(_, v)| v.as_bytes());
        let masks = Masks::sorted(
            auth_val.into_iter().chain(tok_val).chain(
                mask_slices
                    .into_iter()
                    .filter(|part| part.len() >= MIN_MASKED_BYTES),
            ),
        );
        Ok((signed_headers, masks))
    }

    /// Every check the daemon's send ([`SendHandle::http`]) makes of a
    /// request before it is handed to the HTTP client, without resolving a
    /// secret or sending anything: where it goes (scheme, host and port),
    /// its method, its headers, its body's size, and the secrets its `auth`
    /// names, each declared and allowed for its host. Three checks of the
    /// send are not made: the handle's request budget, the resolved secret
    /// (that it is found and is a valid header value), and the one made as
    /// the host's name is resolved (that every address it has is public),
    /// since nothing is resolved here.
    ///
    /// # Errors
    ///
    /// [`HttpError::Denied`], as the send would answer.
    pub fn check_request(&self, req: &HttpRequest) -> Result<PlannedTarget, HttpError> {
        let checked = self.check(req, Rules::Send)?;
        Ok(PlannedTarget::of(&checked.target.url))
    }

    /// Every check of `req` by `rules` but the budget, in the order a
    /// request is checked; no secret is resolved.
    fn check(&self, req: &HttpRequest, rules: Rules) -> Result<Checked, HttpError> {
        let hosts = self.hosts.load();
        let target = http::check_url(
            &req.url,
            |host| {
                hosts.declared.iter().any(|p| host_matches(p, host))
                    || hosts
                        .from_settings
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(host))
            },
            self.allow_public_get,
            req.method,
            req.auth.is_some(),
            &self.policy,
        )?;
        let headers = http::plugin_headers(&req.headers, rules)?;
        let sync_post_allowed =
            if rules == Rules::Call(CallPurpose::Sync) && req.method == HttpMethod::Post {
                self.sync_post_matches(&target, &req.url, &headers)?
            } else {
                false
            };
        let method = http::check_method(rules, req.method, sync_post_allowed)?;
        // An empty body is no body.
        if let Some(body) = req.body.as_ref().filter(|b| !b.is_empty()) {
            if body.len() > self.policy.max_request_bytes {
                return Err(denied(format!(
                    "request body larger than {} bytes",
                    self.policy.max_request_bytes
                )));
            }
            match rules {
                Rules::Send => {}
                Rules::Call(CallPurpose::Sync) if method == reqwest::Method::POST => {}
                Rules::Call(CallPurpose::Sync) => {
                    return Err(denied("a sync may not send a request body"));
                }
                Rules::Call(purpose) => {
                    return Err(denied(format!(
                        "no request body may be sent {}",
                        purpose.during()
                    )));
                }
            }
        }
        if let Some(auth) = &req.auth {
            let fills = self.check_auth(auth, target.host.as_deref(), rules)?;
            for name in &fills {
                if headers.contains_key(name) {
                    return Err(denied(format!(
                        "a request may not set the {name} header that its credential fills"
                    )));
                }
            }
        }
        Ok(Checked {
            target,
            method,
            headers,
        })
    }

    fn sync_post_matches(
        &self,
        target: &http::Target,
        raw_url: &str,
        headers: &HeaderMap,
    ) -> Result<bool, HttpError> {
        if self.sync_post.is_empty() || target.is_public_get {
            return Ok(false);
        }
        if raw_url_has_traversal(raw_url) {
            return Err(denied(
                "sync POST URL contains disallowed path traversal or escaped separators",
            ));
        }
        let path = target.url.path();
        let x_amz_targets: Vec<&HeaderValue> = headers.get_all("x-amz-target").iter().collect();
        for sp in &self.sync_post {
            let host_ok = target
                .host
                .as_deref()
                .is_none_or(|h| host_matches(&sp.host, h));
            if !host_ok || !path_has_prefix(path, &sp.path_prefix) {
                continue;
            }
            if sp.allowed_targets.is_empty() {
                return Ok(true);
            }
            if x_amz_targets.len() == 1 {
                if let Ok(val) = x_amz_targets[0].to_str() {
                    if sp.allowed_targets.iter().any(|allowed| allowed == val) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// The checks of `auth` that come before any secret is resolved: the
    /// headers it fills, and each secret it names.
    fn check_auth(
        &self,
        auth: &Auth,
        host: Option<&str>,
        rules: Rules,
    ) -> Result<Vec<HeaderName>, HttpError> {
        match auth {
            Auth::Bearer { secret } => {
                self.check_secret(secret, host)?;
                Ok(vec![AUTHORIZATION])
            }
            Auth::Basic {
                user_secret,
                password_secret,
            } => {
                self.check_secret(user_secret, host)?;
                self.check_secret(password_secret, host)?;
                Ok(vec![AUTHORIZATION])
            }
            Auth::Header { name, secret } => {
                let name = http::auth_header_name(name, rules)?;
                self.check_secret(secret, host)?;
                Ok(vec![name])
            }
            Auth::Headers { headers: specs } => {
                if specs.is_empty() || specs.len() > MAX_HEADER_AUTH {
                    return Err(denied(format!(
                        "Auth::Headers requires 1 to {MAX_HEADER_AUTH} headers"
                    )));
                }
                let mut out = Vec::with_capacity(specs.len());
                let mut seen = HashSet::with_capacity(specs.len());
                for spec in specs {
                    let name = http::auth_header_name(&spec.name, rules)?;
                    if !seen.insert(name.clone()) {
                        return Err(denied(format!("duplicate auth header {name}")));
                    }
                    self.check_secret(&spec.secret, host)?;
                    out.push(name);
                }
                Ok(out)
            }
            Auth::AwsSigV4 {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
                region,
                service,
            } => {
                validate_sigv4_scope(region, service)?;
                self.check_secret(access_key_secret, host)?;
                self.check_secret(secret_key_secret, host)?;
                if let Some(tok) = session_token_secret {
                    self.check_secret(tok, host)?;
                }
                let mut fills = vec![AUTHORIZATION, HeaderName::from_static("x-amz-date")];
                if session_token_secret.is_some() {
                    fills.push(HeaderName::from_static("x-amz-security-token"));
                }
                if service == "s3" {
                    fills.push(HeaderName::from_static("x-amz-content-sha256"));
                }
                Ok(fills)
            }
            _ => Err(HttpError::Denied {
                reason: "unsupported authentication method".into(),
            }),
        }
    }
}

impl fmt::Debug for HostServices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostServices")
            .field("plugin", &self.plugin)
            .field("hosts", &self.hosts.load())
            .field("allow_public_get", &self.allow_public_get)
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

/// The shortest part of a credential masked on its own in an answer the
/// host masks, in bytes: the value after the header's first blank (after
/// its scheme word, when it has one), and each secret's own value. A
/// shorter one is too likely to be ordinary text, which masking would
/// blank in an answer the plugin reads (a listing, or what its completion
/// reads). The header's whole value is the credential itself and is masked
/// at any length. The same number, for the same reason, as the daemon's
/// masker of what an agent prints (`MIN_MASKED_BYTES` in the server's
/// `secrets::mask`), which this crate cannot reach: the server depends on
/// it, not it on the server.
const MIN_MASKED_BYTES: usize = 8;

/// What the host replaces in an answer to a request with a credential, and
/// in every answer during an action ([`Call::http`]): the values the host
/// added for the credential, each once, longest first, never an empty one;
/// or, for [`mask_secrets`], the secrets a command was given. It holds
/// secret values, so it has no `Debug` and is never logged.
#[derive(Default)]
struct Masks(Vec<Vec<u8>>);

/// What a mask is replaced with.
const MASK: &[u8] = b"[secret]";

impl Masks {
    /// The masks of `header`, the credential's header as the host added it:
    /// its whole value, at any length but empty; and, each only when it is
    /// [`MIN_MASKED_BYTES`] or more, the value after its first blank (the
    /// token after `Bearer`, the base64 after `Basic`, and the token of a
    /// named header whose secret holds a scheme word of its own, as in
    /// `token <value>`) and each of `secrets`.
    fn of(header: &HeaderValue, secrets: &[&Secret]) -> Masks {
        let whole = header.as_bytes();
        let after_scheme = whole
            .iter()
            .position(|b| *b == b' ')
            .map(|blank| &whole[blank + 1..]);
        let own = secrets.iter().map(|secret| secret.expose().as_bytes());
        let parts = after_scheme
            .into_iter()
            .chain(own)
            .filter(|part| part.len() >= MIN_MASKED_BYTES);
        Masks::sorted(std::iter::once(whole).chain(parts))
    }

    /// `values` that are [`MIN_MASKED_BYTES`] or more ([`Self::sorted`]):
    /// secrets on their own, of which nothing shorter is masked.
    fn of_values<'a>(values: impl IntoIterator<Item = &'a [u8]>) -> Masks {
        Masks::sorted(
            values
                .into_iter()
                .filter(|value| value.len() >= MIN_MASKED_BYTES),
        )
    }

    /// `values`, each once, longest first. An empty value, which would be
    /// found everywhere, is never searched for.
    fn sorted<'a>(values: impl IntoIterator<Item = &'a [u8]>) -> Masks {
        let mut masks: Vec<Vec<u8>> = values
            .into_iter()
            .filter(|value| !value.is_empty())
            .map(<[u8]>::to_vec)
            .collect();
        // Longest first, so that the first found where several begin is
        // the one that covers the most; equal ones side by side, once.
        masks.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        masks.dedup();
        Masks(masks)
    }

    /// `answer` with each mask replaced in its body and in every header's
    /// value; its status as it came.
    fn applied(&self, mut answer: HttpResponse) -> HttpResponse {
        if self.0.is_empty() {
            return answer;
        }
        answer.body = self.masked(&answer.body);
        for (_, value) in &mut answer.headers {
            let masked = self.masked(value.as_bytes());
            // A whole mask of UTF-8 in UTF-8 begins and ends on a character
            // boundary, and the mark is ASCII: the text stays UTF-8.
            *value = String::from_utf8_lossy(&masked).into_owned();
        }
        answer
    }

    /// `bytes` with the union of every occurrence of every mask replaced:
    /// each is found wherever it begins, inside another occurrence or
    /// overlapping one included, and each run of bytes they cover together
    /// becomes one `[secret]`. So no part of a value is left beside the
    /// mark, however its occurrences overlap.
    fn masked(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        // Where the bytes covered so far end; nothing at or after it is.
        let mut end = 0;
        for (at, &byte) in bytes.iter().enumerate() {
            let rest = &bytes[at..];
            // Longest first: the first that begins here covers the most.
            match self.0.iter().find(|mask| rest.starts_with(mask)) {
                Some(mask) => {
                    // A run begins here, unless the byte before is covered.
                    if at == 0 || at > end {
                        out.extend_from_slice(MASK);
                    }
                    end = end.max(at + mask.len());
                }
                None if at >= end => out.push(byte),
                None => {}
            }
        }
        out
    }
}

/// `text` with each of `secrets`' values that is 8 bytes or more replaced
/// as the daemon's send masks an answer ([`SendHandle::http`]): every
/// occurrence, overlapping ones included, and each run of bytes they cover
/// together one `[secret]`; a shorter value is left as it is. For what a
/// command given those secrets printed, before anything is made of it.
pub fn mask_secrets(text: &[u8], secrets: &[(String, Secret)]) -> Vec<u8> {
    Masks::of_values(secrets.iter().map(|(_, secret)| secret.expose().as_bytes())).masked(text)
}

/// A header value holding a secret. The error names the key, never the value.
fn sensitive(text: String, key: &str) -> Result<HeaderValue, HttpError> {
    let mut value = HeaderValue::try_from(text)
        .map_err(|_| denied(format!("secret {key:?} is not a valid header value")))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Cooperative cancellation handle for a [`CallHandle`]. Dropping a runtime's
/// guard cancels in-flight HTTP and secret-resolution awaits without cloning the
/// call handle into plugin state.
#[derive(Clone)]
pub struct CallCancel(tokio::sync::watch::Sender<bool>);

impl CallCancel {
    /// Signals cancellation to any in-flight `Call::http` await and future calls.
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    /// Whether cancellation has been signalled.
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }
}

impl fmt::Debug for CallCancel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallCancel")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// One call into a plugin. It counts the call's requests and log lines
/// against their budgets; clones are cheap and share them. Its requests
/// only read, whatever its purpose.
#[derive(Clone)]
pub struct CallHandle(Arc<Call>);

/// The daemon's own send of an approved plan ([`HostServices::begin_send`]):
/// the one handle whose requests may write and carry a body. No runtime's
/// call takes one. Clones are cheap and share its request budget.
#[derive(Clone)]
pub struct SendHandle(Arc<Call>);

struct Call {
    services: Arc<HostServices>,
    rules: Rules,
    requests: AtomicU64,
    log_lines: AtomicU64,
    cancel_tx: tokio::sync::watch::Sender<bool>,
}

async fn wait_cancelled(rx: &mut tokio::sync::watch::Receiver<bool>) {
    if rx.wait_for(|cancelled| *cancelled).await.is_err() {
        std::future::pending::<()>().await;
    }
}

impl Call {
    fn is_cancelled(&self) -> bool {
        *self.cancel_tx.borrow()
    }

    /// Sends `req` if the policy allows it by the call's rules. Every check
    /// runs before anything leaves the host; secrets are resolved last.
    ///
    /// Every request goes with `Accept-Encoding: identity` (a plugin may set
    /// none: [`HostServices::check`]). An answer during an action
    /// ([`Rules::of_an_action`]), and any answer to a request with a
    /// credential, is masked ([`Masks`]) before anything else is given it.
    /// During an action an encoded body is dropped ([`unencoded`]) and a
    /// body masking took over the read bound is dropped
    /// ([`within_read_bound`]), the headers kept; a sync is never handed an
    /// emptied answer: either is an error ([`sync_answer`]). A sync's
    /// answer to a request without a credential is handed on as it came.
    async fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        if self.is_cancelled() {
            return Err(HttpError::Transport {
                message: CALL_CANCELLED.into(),
            });
        }
        let services = &*self.services;
        let policy = &services.policy;

        let count = self.requests.fetch_add(1, Ordering::Relaxed) + 1;
        if count > u64::from(policy.max_requests_per_call) {
            return Err(denied(format!(
                "more than {} requests in one call",
                policy.max_requests_per_call
            )));
        }
        let Checked {
            target,
            method,
            mut headers,
        } = services.check(&req, self.rules)?;
        // An empty body is no body.
        let body = req.body.filter(|b| !b.is_empty());
        let mut cancel_rx = self.cancel_tx.subscribe();
        let mut masks = Masks::default();
        if let Some(auth) = &req.auth {
            let host = target.host.as_deref();
            let body_bytes = body.as_deref().unwrap_or(&[]);
            let (added_headers, added_masks) = tokio::select! {
                biased;
                () = wait_cancelled(&mut cancel_rx) => {
                    return Err(HttpError::Transport {
                        message: CALL_CANCELLED.into(),
                    });
                }
                res = services.credential(
                    auth,
                    host,
                    self.rules,
                    &method,
                    &target.url,
                    &headers,
                    body_bytes,
                ) => res?,
            };
            for (name, value) in added_headers {
                headers.insert(name, value);
            }
            masks = added_masks;
        }
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
        let answer = tokio::select! {
            biased;
            () = wait_cancelled(&mut cancel_rx) => {
                return Err(HttpError::Transport {
                    message: CALL_CANCELLED.into(),
                });
            }
            res = http::send(&services.client, policy, method, target.url, headers, body) => res?,
        };
        if req.auth.is_some() || self.rules.of_an_action() {
            let max = policy.max_response_bytes;
            if self.rules == Rules::Call(CallPurpose::Sync) {
                return sync_answer(answer, &masks, max);
            }
            Ok(within_read_bound(masks.applied(unencoded(answer)), max))
        } else {
            Ok(within_read_bound(answer, policy.max_response_bytes))
        }
    }

    async fn http_batch(&self, reqs: Vec<HttpRequest>) -> Vec<Result<HttpResponse, HttpError>> {
        if self.is_cancelled() {
            return reqs
                .into_iter()
                .map(|_| {
                    Err(HttpError::Transport {
                        message: CALL_CANCELLED.into(),
                    })
                })
                .collect();
        }
        if reqs.is_empty() {
            return Vec::new();
        }
        if reqs.len() > MAX_BATCH_REQUESTS {
            let msg = format!(
                "batch has {} requests, max {MAX_BATCH_REQUESTS}",
                reqs.len()
            );
            return reqs.into_iter().map(|_| Err(denied(msg.clone()))).collect();
        }
        stream::iter(reqs.into_iter().map(|req| self.http(req)))
            .buffered(MAX_BATCH_CONCURRENCY)
            .collect()
            .await
    }
}

/// `answer`, its body dropped when masking made it longer than `max`, the
/// most a body may be as it is read: a short mask can grow a body (a
/// 1-byte one echoed between other bytes, four and a half times), and a
/// body over the bound is not handed on. Its status and headers are kept,
/// as an encoded answer's are ([`unencoded`]).
fn within_read_bound(mut answer: HttpResponse, max: usize) -> HttpResponse {
    if answer.body.len() > max {
        answer.body = Vec::new();
    }
    answer
}

/// `answer`, its body dropped when a `Content-Encoding` it has is anything
/// but `identity` (in any case, white space around it aside): the masks
/// cannot see inside an encoded body, so none is handed on. Its status and
/// headers are kept.
fn unencoded(mut answer: HttpResponse) -> HttpResponse {
    if encoded(&answer) {
        answer.body = Vec::new();
    }
    answer
}

/// Whether `answer` has a `Content-Encoding` that is anything but
/// `identity` (white space around it aside, in any case).
fn encoded(answer: &HttpResponse) -> bool {
    answer.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-encoding")
            && !value.trim().eq_ignore_ascii_case("identity")
    })
}

/// The reason a sync's authenticated answer with an encoded body is refused.
const ENCODED_ANSWER: &str =
    "the answer to a read with a credential was encoded, so the host could not mask it";

/// A sync's answer to a request with a credential: masked, or an error,
/// never emptied.
///
/// A body in an encoding is [`HttpError::Denied`] with [`ENCODED_ANSWER`],
/// since the masks cannot see inside it; a body masking made longer than
/// `max` is [`HttpError::TooLarge`]. Either, handed on emptied, would read
/// as a page with nothing on it, and a plugin that ends its listing on it
/// would have the host remove that resource's records. An encoded answer
/// with no body (a `HEAD`'s, a 304) has nothing to mask and is handed on,
/// its headers masked.
fn sync_answer(answer: HttpResponse, masks: &Masks, max: usize) -> Result<HttpResponse, HttpError> {
    if encoded(&answer) && !answer.body.is_empty() {
        return Err(denied(ENCODED_ANSWER));
    }
    let masked = masks.applied(answer);
    if masked.body.len() > max {
        return Err(HttpError::TooLarge);
    }
    Ok(masked)
}

impl SendHandle {
    /// Sends one request of an approved plan: every check
    /// [`HostServices::check_request`] makes, the budget, and the public
    /// address of the host's name as it is resolved; then the secret `auth`
    /// names is added and the request sent.
    ///
    /// The answer comes back with what the host added for the credential
    /// masked, so that nothing given the answer (the daemon, the plugin's
    /// completion, and through it a run's error or outcome, an event, the
    /// plugin's own status, the log) ever holds it, whatever the service
    /// echoes. Every occurrence, overlapping ones included, in the body (as
    /// bytes, UTF-8 or not) and in every header's value, is found, and each
    /// run of bytes they cover together becomes one `[secret]`, of each of
    /// these:
    ///
    /// - the whole value of the header the host added (`Bearer <token>`,
    ///   `Basic <base64>`, or a named header's value), at any length but
    ///   empty: it is the credential itself;
    /// - that value after its first blank (the token alone after `Bearer`,
    ///   the base64 alone after `Basic`, and the token of a named header
    ///   whose secret is written with a scheme word, as `token <value>`),
    ///   when it is 8 bytes or more;
    /// - each secret's own value the credential used, when it is 8 bytes or
    ///   more.
    ///
    /// A part of the value, or a secret on its own, is masked only from 8
    /// bytes: shorter, it is too likely to be ordinary text. The whole value
    /// is masked at any length, so a named header whose value is very short
    /// blanks that text wherever it occurs in the answer the completion
    /// reads.
    ///
    /// The host asks for an answer that is not encoded
    /// (`Accept-Encoding: identity`, which a plan may not set itself), and
    /// an answer whose `Content-Encoding` is anything but `identity` comes
    /// back with no body, its headers masked and kept: the masks cannot see
    /// inside an encoded body. The body is masked whole, as the bytes read,
    /// after the last of them came, and a body that masking made longer
    /// than the bound a body may have as read (5 MiB) comes back empty, its
    /// headers kept; the status and the rest of the answer are left as they
    /// came. Every answer of the send is masked, a 4xx or 5xx as well as a
    /// 2xx, so whatever reaches the plugin's completion is masked.
    ///
    /// What it leaves open:
    /// - an echo the service transforms (percent-encoded, escaped in JSON,
    ///   in another case, the token in base64) or gives only a part of is
    ///   not recognised;
    /// - a part of the value or a secret shorter than 8 bytes is not masked
    ///   on its own: a short token only inside `Bearer <token>` (a `Basic`
    ///   user name or password can be short too);
    /// - a secret's value a plugin is given by another road is not this
    ///   code's concern.
    pub async fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.0.http(req).await
    }
}

impl fmt::Debug for SendHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendHandle")
            .field("plugin", &self.0.services.plugin)
            .field("requests", &self.0.requests.load(Ordering::Relaxed))
            .finish()
    }
}

impl CallHandle {
    /// Returns a cancellation handle for this call without cloning `CallHandle`.
    pub fn cancel_handle(&self) -> CallCancel {
        CallCancel(self.0.cancel_tx.clone())
    }

    /// Cancels this call, aborting any in-flight `http` await and refusing future ones.
    pub fn cancel(&self) {
        self.0.cancel_tx.send_replace(true);
    }

    /// Whether this call has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    /// Sends `req` if the policy allows it for the call's purpose: a read.
    /// Every check runs before anything leaves the host; secrets are
    /// resolved last.
    ///
    /// The one rule for what comes back: every answer the host hands a
    /// plugin during an action is masked, and so is a sync's answer to a
    /// request with a credential.
    ///
    /// - While a plugin plans an action or reads an action's answers
    ///   ([`CallPurpose::Plan`], [`CallPurpose::Complete`]) its own read is
    ///   treated as the daemon's send is ([`SendHandle::http`]): its own
    ///   `Accept-Encoding` is refused and the host asks for `identity`, an
    ///   answer that says it is encoded comes back with no body, what the
    ///   host added for the credential is masked in the body and in every
    ///   header's value, and a body masking took over the read bound comes
    ///   back empty. So what a plugin puts in a plan or in an outcome from
    ///   such an answer never holds the credential, whatever the service
    ///   echoes.
    /// - A sync's request ([`CallPurpose::Sync`]) asks for `identity` as
    ///   every request does. Its answer, when the request carries a
    ///   credential, is masked the same way, so a listing never holds the
    ///   credential either; but a sync is never handed an emptied answer:
    ///   one whose body is encoded is [`HttpError::Denied`] (`the answer
    ///   to a read with a credential was encoded, so the host could not
    ///   mask it`), and one whose body masking made longer than the read
    ///   bound is [`HttpError::TooLarge`]. A short named header, masked at
    ///   any length, blanks that text wherever it occurs in a listing too.
    ///   A sync's answer to a request without a credential is handed on as
    ///   it came.
    pub async fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.0.http(req).await
    }

    /// Sends up to [`MAX_BATCH_REQUESTS`] requests concurrently (max 8 in flight),
    /// sharing this call's request budget and cancellation handle, and returns
    /// answers in the input order.
    pub async fn http_batch(&self, reqs: Vec<HttpRequest>) -> Vec<Result<HttpResponse, HttpError>> {
        self.0.http_batch(reqs).await
    }

    /// Logs a plugin message as a tracing event carrying the plugin id. Control
    /// characters and bidi marks are escaped first, then the text is cut to 2 KiB.
    /// After 100 lines in one call, one warning says the rest are dropped.
    pub fn log(&self, level: LogLevel, message: &str) {
        let plugin = &self.0.services.plugin;
        let line = self.0.log_lines.fetch_add(1, Ordering::Relaxed) + 1;
        if line > MAX_LOG_LINES {
            if line == MAX_LOG_LINES + 1 {
                tracing::warn!(plugin = %plugin, "further log lines from this call were dropped");
            }
            return;
        }
        let message = log_text(message, MAX_LOG_BYTES);
        match level {
            LogLevel::Debug => tracing::debug!(plugin = %plugin, "{message}"),
            LogLevel::Info => tracing::info!(plugin = %plugin, "{message}"),
            LogLevel::Warn => tracing::warn!(plugin = %plugin, "{message}"),
            LogLevel::Error => tracing::error!(plugin = %plugin, "{message}"),
            _ => tracing::info!(plugin = %plugin, "{message}"),
        }
    }
}

impl fmt::Debug for CallHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = f.debug_struct("CallHandle");
        out.field("plugin", &self.0.services.plugin);
        // `begin_call` makes every call handle, always with a call's rules.
        if let Rules::Call(purpose) = self.0.rules {
            out.field("purpose", &purpose);
        }
        out.field("requests", &self.0.requests.load(Ordering::Relaxed))
            .finish()
    }
}

/// Plugin text made safe to log: each [`hidden`] character (control
/// characters, line and paragraph separators, bidi marks, and those that
/// draw nothing) becomes a `\u{..}` escape (`\n` and the like for the common
/// ones), so a plugin cannot forge log lines, send terminal escapes, reorder
/// what a reader sees or hide a part of it. The escaped text is cut to at
/// most `max` bytes, never inside a character or an escape.
fn log_text(message: &str, max: usize) -> String {
    let mut out = String::new();
    let mut piece = String::new();
    for c in message.chars() {
        piece.clear();
        if hidden(c) {
            piece.extend(c.escape_default());
        } else {
            piece.push(c);
        }
        if out.len() + piece.len() > max {
            break;
        }
        out.push_str(&piece);
    }
    out
}

fn parse_setting_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        let url = reqwest::Url::parse(trimmed).ok()?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port_or_known_default() != Some(443)
        {
            return None;
        }
        let domain = url.domain()?;
        let host = normalise_host(domain).ok()?;
        (!http::is_ip_host(&host)).then_some(host)
    } else {
        let host = normalise_host(trimmed).ok()?;
        (!http::is_ip_host(&host)).then_some(host)
    }
}

fn raw_url_has_traversal(raw_url: &str) -> bool {
    let after_scheme = raw_url.split_once("://").map_or(raw_url, |(_, rest)| rest);
    let raw_path = after_scheme
        .find('/')
        .map_or("", |idx| &after_scheme[idx..])
        .split(['?', '#'])
        .next()
        .unwrap_or("");
    let lower = raw_path.to_ascii_lowercase();
    lower.contains("..")
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains('\\')
}

fn path_has_prefix(path: &str, prefix: &str) -> bool {
    if prefix == "/" {
        return path.starts_with('/');
    }
    path == prefix
        || (prefix.ends_with('/') && path.starts_with(prefix))
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn validate_sigv4_scope(region: &str, service: &str) -> Result<(), HttpError> {
    let valid_part = |s: &str| {
        !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if !valid_part(region) {
        return Err(denied("invalid AWS SigV4 region"));
    }
    if !valid_part(service) {
        return Err(denied("invalid AWS SigV4 service"));
    }
    Ok(())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, HttpError> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key).map_err(|_| denied("invalid AWS SigV4 HMAC key"))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn uri_encode(input: &str, keep_slash: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && b == b'/');
        if unreserved {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0f) as usize]));
        }
    }
    out
}

fn percent_decode_bytes(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn uri_encode_bytes(bytes: &[u8], keep_slash: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let unreserved = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && b == b'/');
        if unreserved {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0f) as usize]));
        }
    }
    out
}

fn canonical_query_string(url: &reqwest::Url) -> String {
    let Some(query) = url.query() else {
        return String::new();
    };
    if query.is_empty() {
        return String::new();
    }
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            let dk = uri_encode_bytes(&percent_decode_bytes(k), false);
            let dv = uri_encode_bytes(&percent_decode_bytes(v), false);
            (dk, dv)
        })
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn collapse_header_whitespace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_space = false;
    for ch in raw.trim().chars() {
        if ch == ' ' || ch == '\t' {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else {
            out.push(ch);
            in_space = false;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sign_aws_sigv4(
    method: &reqwest::Method,
    url: &reqwest::Url,
    headers: &HeaderMap,
    body: &[u8],
    access_key: &str,
    secret_key: &str,
    session_token: Option<&str>,
    region: &str,
    service: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(Vec<(HeaderName, HeaderValue)>, String), HttpError> {
    if access_key.is_empty() || secret_key.is_empty() {
        return Err(denied("AWS SigV4 credentials must not be empty"));
    }
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_hash = hex_lower(&Sha256::digest(body));

    let mut added = Vec::new();
    let amz_date_val =
        HeaderValue::from_str(&amz_date).map_err(|_| denied("invalid AWS SigV4 date header"))?;
    added.push((HeaderName::from_static("x-amz-date"), amz_date_val));
    if let Some(tok) = session_token {
        let tok_val = sensitive(tok.to_string(), "session_token")?;
        added.push((HeaderName::from_static("x-amz-security-token"), tok_val));
    }
    if service == "s3" {
        let hash_val = HeaderValue::from_str(&payload_hash)
            .map_err(|_| denied("invalid AWS SigV4 payload hash header"))?;
        added.push((HeaderName::from_static("x-amz-content-sha256"), hash_val));
    }

    let host_val = match (url.host_str(), url.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        _ => return Err(denied("the URL has no host")),
    };

    let mut canon_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    canon_headers.insert("host".to_string(), vec![host_val]);
    for (name, value) in headers {
        let val = value
            .to_str()
            .map_err(|_| denied(format!("non-UTF8 header {name}")))?;
        canon_headers
            .entry(name.as_str().to_ascii_lowercase())
            .or_default()
            .push(collapse_header_whitespace(val));
    }
    for (name, value) in &added {
        let val = value
            .to_str()
            .map_err(|_| denied(format!("invalid header {name}")))?;
        canon_headers
            .entry(name.as_str().to_ascii_lowercase())
            .or_default()
            .push(collapse_header_whitespace(val));
    }

    let mut canonical_headers_str = String::new();
    let mut signed_headers_list = Vec::with_capacity(canon_headers.len());
    for (name, values) in canon_headers {
        let _ = writeln!(canonical_headers_str, "{name}:{}", values.join(","));
        signed_headers_list.push(name);
    }
    let signed_headers = signed_headers_list.join(";");

    let canonical_uri = if service == "s3" {
        uri_encode_bytes(&percent_decode_bytes(url.path()), true)
    } else {
        uri_encode(url.path(), true)
    };
    let canonical_query = canonical_query_string(url);
    let canonical_request = format!(
        "{}\n{canonical_uri}\n{canonical_query}\n{canonical_headers_str}\n{signed_headers}\n{payload_hash}",
        method.as_str()
    );

    let credential_scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let request_hash = hex_lower(&Sha256::digest(canonical_request.as_bytes()));
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{request_hash}");

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    )?;
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, service.as_bytes())?;
    let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes())?);

    let auth_header = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    let auth_val = sensitive(auth_header, "aws_sigv4")?;
    added.push((AUTHORIZATION, auth_val));
    Ok((added, signature))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_text_escapes_controls_and_bidi_marks() {
        assert_eq!(log_text("a\nb\u{1b}[0m", 100), "a\\nb\\u{1b}[0m");
        assert_eq!(
            log_text("\u{2028}\u{2029}\u{202a}\u{202e}\u{2066}\u{2069}", 100),
            "\\u{2028}\\u{2029}\\u{202a}\\u{202e}\\u{2066}\\u{2069}"
        );
        // A zero-width space, the Arabic letter mark and a tag character.
        assert_eq!(
            log_text("a\u{200b}b\u{61c}c\u{e0041}", 100),
            "a\\u{200b}b\\u{61c}c\\u{e0041}"
        );
        assert_eq!(log_text("é \u{2065}", 100), "é \\u{2065}");
    }

    #[test]
    fn masks_are_replaced_longest_first_in_bytes_that_need_not_be_utf8() {
        let header = HeaderValue::from_static("Bearer t0ken-5ecret");
        let token = Secret::new("t0ken-5ecret");
        let masks = Masks::of(&header, &[&token]);
        let mut body = vec![0xff];
        body.extend_from_slice(b"a Bearer t0ken-5ecret b t0ken-5ecret c Bearer x");
        body.push(0xfe);
        let mut want = vec![0xff];
        want.extend_from_slice(b"a [secret] b [secret] c Bearer x");
        want.push(0xfe);
        assert_eq!(masks.masked(&body), want);
        // Nothing to mask: the bytes as they came.
        assert_eq!(Masks::default().masked(&body), body);
        // Seven bytes: only inside the whole header value.
        let header = HeaderValue::from_static("Bearer 7-bytes");
        let short = Secret::new("7-bytes");
        let masks = Masks::of(&header, &[&short]);
        assert_eq!(
            masks.masked(b"Bearer 7-bytes and 7-bytes"),
            b"[secret] and 7-bytes"
        );
    }

    #[test]
    fn overlapping_occurrences_are_masked_whole() {
        // A periodic token echoed overlapping itself: found at 0 and at 4,
        // so all 15 bytes are covered, and none is left beside the mark.
        let header = HeaderValue::from_static("Bearer 5ec-5ec-5ec");
        let token = Secret::new("5ec-5ec-5ec");
        let masks = Masks::of(&header, &[&token]);
        assert_eq!(masks.masked(b"<5ec-5ec-5ec-5ec>"), b"<[secret]>");
        // A user whose end is the password's beginning, echoed joined.
        let (user, password) = (
            Secret::new("usr-shared-tail"),
            Secret::new("shared-tail-pw"),
        );
        let header = HeaderValue::from_static("Basic dXNyLXNoYXJlZC10YWlsOnNoYXJlZC10YWlsLXB3");
        let masks = Masks::of(&header, &[&user, &password]);
        assert_eq!(masks.masked(b"is usr-shared-tail-pw."), b"is [secret].");
        // Two occurrences side by side are one run, and one mark; apart,
        // one mark each.
        assert_eq!(
            masks.masked(b"usr-shared-tailusr-shared-tail usr-shared-tail"),
            b"[secret] [secret]"
        );
    }

    #[test]
    fn the_whole_value_at_any_length_and_nothing_empty_is_searched_for() {
        // A named header's whole value is the credential: masked at any
        // length, a short one wherever it occurs.
        let header = HeaderValue::from_static("xyz");
        let masks = Masks::of(&header, &[&Secret::new("xyz")]);
        assert_eq!(
            masks.masked(b"key xyz, again xyz."),
            b"key [secret], again [secret]."
        );
        // An empty value is no mask: the answer comes back as it was, and
        // the reading ends.
        let header = HeaderValue::from_static("");
        let masks = Masks::of(&header, &[&Secret::new("")]);
        assert!(masks.0.is_empty());
        assert_eq!(masks.masked(b"status 1 of 1"), b"status 1 of 1");
        // A part, or a secret on its own, only from 8 bytes: a token of 3
        // bytes is masked inside `Bearer xyz`, not alone.
        let header = HeaderValue::from_static("Bearer xyz");
        let masks = Masks::of(&header, &[&Secret::new("xyz")]);
        assert_eq!(masks.masked(b"Bearer xyz and xyz"), b"[secret] and xyz");
        // A named header whose secret is written with a scheme word of its
        // own: the token after its first blank is masked too, from 8 bytes.
        let header = HeaderValue::from_static("token tok-5ecret-1");
        let masks = Masks::of(&header, &[&Secret::new("token tok-5ecret-1")]);
        assert_eq!(
            masks.masked(b"token tok-5ecret-1, tok-5ecret-1, token"),
            b"[secret], [secret], token"
        );
        let header = HeaderValue::from_static("token 7-bytes");
        let masks = Masks::of(&header, &[&Secret::new("token 7-bytes")]);
        assert_eq!(
            masks.masked(b"token 7-bytes and 7-bytes"),
            b"[secret] and 7-bytes"
        );
        // Of the secrets a command printed, also only from 8 bytes.
        let given = |value: &str| vec![("NAME".to_owned(), Secret::new(value))];
        assert_eq!(mask_secrets(b"a xyz b", &given("xyz")), b"a xyz b");
        assert_eq!(
            mask_secrets(b"a 8-bytes! b", &given("8-bytes!")),
            b"a [secret] b"
        );
        assert_eq!(mask_secrets(b"a b", &given("")), b"a b");
    }

    #[test]
    fn an_encoded_answer_keeps_its_headers_and_no_body() {
        let answer = |encoding: Option<&str>| {
            HttpResponse::new(
                200,
                encoding
                    .map(|e| ("content-encoding".to_owned(), e.to_owned()))
                    .into_iter()
                    .collect(),
                b"body".to_vec(),
            )
        };
        for kept in [None, Some("identity"), Some(" Identity ")] {
            assert_eq!(unencoded(answer(kept)).body, b"body", "{kept:?}");
        }
        for dropped in ["gzip", "br", "identity, gzip", ""] {
            let given = unencoded(answer(Some(dropped)));
            assert!(given.body.is_empty(), "{dropped:?}");
            assert_eq!(given.header("content-encoding"), Some(dropped));
        }
    }

    #[test]
    fn a_masked_body_over_the_read_bound_is_not_handed_on() {
        // A 1-byte named header, and a body of that byte repeated, as long
        // as a body may be read.
        let masks = Masks::of(&HeaderValue::from_static("x"), &[]);
        let max = HttpPolicy::default().max_response_bytes;
        let answer = |body: Vec<u8>| {
            HttpResponse::new(200, vec![("x-echo".to_owned(), "x and x".to_owned())], body)
        };
        let handed = |body| within_read_bound(masks.applied(answer(body)), max);
        // Side by side, its occurrences are one run and one mark.
        let given = handed(b"x".repeat(max));
        assert_eq!(given.body, MASK);
        // Each between other bytes, it grows the body four and a half
        // times: over the bound, it is dropped; the status and the masked
        // headers are kept.
        let given = handed(b"x-".repeat(max / 2));
        assert!(given.body.is_empty());
        assert_eq!(
            (given.status, given.header("x-echo")),
            (200, Some("[secret] and [secret]"))
        );
        // Grown but within the bound, it is handed on masked.
        let given = handed(b"x-".repeat(1000));
        assert_eq!(given.body, b"[secret]-".repeat(1000));
    }

    #[test]
    fn a_syncs_answer_is_masked_or_an_error_never_emptied() {
        // A 1-byte named header, as in the test above.
        let masks = Masks::of(&HeaderValue::from_static("x"), &[]);
        let max = HttpPolicy::default().max_response_bytes;
        let answer = |encoding: Option<&str>, body: Vec<u8>| {
            let mut headers = vec![("x-echo".to_owned(), "x".to_owned())];
            headers.extend(encoding.map(|e| ("content-encoding".to_owned(), e.to_owned())));
            HttpResponse::new(200, headers, body)
        };
        // Plain and within the bound: masked, body and headers.
        let given = sync_answer(answer(None, b"a x b".to_vec()), &masks, max).unwrap();
        assert_eq!(given.body, b"a [secret] b");
        assert_eq!(given.header("x-echo"), Some("[secret]"));
        // An encoded body: an error naming no header value.
        for enc in ["gzip", "zstd", "identity, gzip", ""] {
            assert_eq!(
                sync_answer(answer(Some(enc), b"\x1f\x8b".to_vec()), &masks, max),
                Err(denied(ENCODED_ANSWER)),
                "{enc:?}"
            );
        }
        // An encoded answer with no body has nothing to mask: handed on.
        let given = sync_answer(answer(Some("gzip"), Vec::new()), &masks, max).unwrap();
        assert_eq!(given.header("x-echo"), Some("[secret]"));
        // Grown past the read bound by masking: too large, never an empty page.
        assert_eq!(
            sync_answer(answer(None, b"x-".repeat(max / 2)), &masks, max),
            Err(HttpError::TooLarge)
        );
    }

    #[test]
    fn log_text_cuts_after_escaping_on_whole_characters_and_escapes() {
        assert_eq!(log_text("abc", 5), "abc");
        assert_eq!(log_text("abcdef", 4), "abcd");
        // 'é' is two bytes; it does not fit in the second byte.
        assert_eq!(log_text("aé", 2), "a");
        // `\n` escapes to two bytes: three fit in 7, and no escape is split.
        assert_eq!(log_text("\n\n\n\n", 7), "\\n\\n\\n");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn http2_multiplexes_concurrent_requests_over_one_tls_connection() {
        use std::convert::Infallible;
        use std::sync::atomic::AtomicUsize;

        use http_body_util::Full;
        use hyper::body::Bytes;
        use hyper::server::conn::http2;
        use hyper::service::service_fn;
        use hyper_util::rt::{TokioExecutor, TokioIo};
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        use smithagents_plugin_protocol::Manifest;
        use tokio::net::TcpListener;
        use tokio::sync::Barrier;
        use tokio_rustls::TlsAcceptor;

        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let cert = rcgen::CertificateParams::new(vec!["h2.example".to_owned()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let cert_der = cert.der().clone();
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut tls_cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der.clone()], key_der)
            .unwrap();
        tls_cfg.alpn_protocols = vec![b"h2".to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(tls_cfg));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tcp_conns = Arc::new(AtomicUsize::new(0));
        let tcp_conns_srv = Arc::clone(&tcp_conns);
        let barrier = Arc::new(Barrier::new(4));

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    break;
                };
                tcp_conns_srv.fetch_add(1, Ordering::SeqCst);
                let acceptor = acceptor.clone();
                let barrier = Arc::clone(&barrier);
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let service = service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                        let barrier = Arc::clone(&barrier);
                        async move {
                            assert_eq!(req.version(), hyper::Version::HTTP_2);
                            if req.uri().path().starts_with("/ping/") {
                                barrier.wait().await;
                            }
                            Ok::<_, Infallible>(hyper::Response::new(Full::new(
                                Bytes::from_static(b"h2-ok"),
                            )))
                        }
                    });
                    let _ = http2::Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(tls), service)
                        .await;
                });
            }
        });

        let manifest = Manifest::parse(
            "id = \"h2-plug\"\nname = \"H2\"\nversion = \"0.1.0\"\ncontract = 2\n\
             host = \"in-process\"\nhosts = [\"h2.example\"]\n",
        )
        .unwrap();
        let reqwest_cert = reqwest::Certificate::from_der(cert_der.as_ref()).unwrap();
        let client = http::client_builder()
            .add_root_certificate(reqwest_cert)
            .resolve_to_addrs("h2.example", &[addr])
            .build()
            .unwrap();
        let mut services = HostServices::new(
            &manifest,
            Arc::new(crate::StaticSecrets(HashMap::new())),
            HttpPolicy::default(),
        )
        .unwrap();
        services.client = client;
        let call = Arc::new(services).begin_call(CallPurpose::Sync);

        // First request establishes and advertises the ALPN h2 connection in the pool.
        let warmup = call
            .http(HttpRequest::get("https://h2.example/warmup"))
            .await
            .unwrap();
        assert_eq!(warmup.status, 200);
        assert_eq!(warmup.body, b"h2-ok");

        // All 4 concurrent requests multiplex across that single TCP connection.
        let mut futs = Vec::new();
        for i in 0..4 {
            let call = call.clone();
            futs.push(tokio::spawn(async move {
                call.http(HttpRequest::get(format!("https://h2.example/ping/{i}")))
                    .await
            }));
        }
        for fut in futs {
            let resp = fut.await.unwrap().unwrap();
            assert_eq!(resp.status, 200);
            assert_eq!(resp.body, b"h2-ok");
        }
        assert_eq!(
            tcp_conns.load(Ordering::SeqCst),
            1,
            "expected all 4 concurrent HTTP/2 streams on 1 TCP connection"
        );
        server_task.abort();
    }

    #[test]
    fn aws_sigv4_matches_aws_test_vector_get_vanilla_query_order_key() {
        use chrono::TimeZone;

        // Official AWS SigV4 Test Suite vector: get-vanilla-query-order-key
        let ts = chrono::Utc
            .with_ymd_and_hms(2015, 8, 30, 12, 36, 0)
            .unwrap();
        let url = reqwest::Url::parse("https://example.amazonaws.com/?Param2=value2&Param1=value1")
            .unwrap();
        let (added, sig) = sign_aws_sigv4(
            &reqwest::Method::GET,
            &url,
            &HeaderMap::new(),
            b"",
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            None,
            "us-east-1",
            "service",
            ts,
        )
        .unwrap();
        let auth = added
            .iter()
            .find(|(n, _)| *n == AUTHORIZATION)
            .unwrap()
            .1
            .to_str()
            .unwrap();
        assert_eq!(
            sig,
            "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500"
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500"
        );
    }

    #[test]
    fn wildcard_hosts_hosts_from_settings_and_allow_public_get() {
        let toml = r#"
id = "dyn-plug"
name = "Dynamic"
version = "0.1.0"
contract = 3
host = "wasm"
entry = "dyn.wasm"
hosts = ["*.github.com"]
hosts_from_settings = ["site_url", "extra_hosts"]
allow_public_get = true

[[secrets]]
key = "tok"
label = "Token"
hosts = ["*.github.com"]

[[settings]]
key = "site_url"
label = "Site URL"
kind = "text"

[[settings]]
key = "extra_hosts"
label = "Extra"
kind = "list"
"#;
        let m = Manifest::parse(toml).unwrap();
        let svc = HostServices::new(
            &m,
            Arc::new(crate::StaticSecrets(HashMap::new())),
            HttpPolicy::default(),
        )
        .unwrap();

        // Wildcard matches subdomain with auth, rejects apex & suffix spoofing.
        assert!(svc
            .check(
                &HttpRequest::get("https://api.github.com/user").with_auth(Some(Auth::Bearer {
                    secret: "tok".into()
                })),
                Rules::Call(CallPurpose::Sync)
            )
            .is_ok());
        assert!(matches!(
            svc.check(
                &HttpRequest::get("https://github.com/user").with_auth(Some(Auth::Bearer {
                    secret: "tok".into()
                })),
                Rules::Call(CallPurpose::Sync)
            ),
            Err(HttpError::Denied { .. })
        ));

        // allow_public_get permits unauthenticated GET/HEAD to undeclared host,
        // refuses auth and refuses POST.
        assert!(svc
            .check(
                &HttpRequest::get("https://public.example.org/data"),
                Rules::Call(CallPurpose::Sync)
            )
            .is_ok());
        assert!(matches!(
            svc.check(
                &HttpRequest::get("https://public.example.org/data").with_auth(Some(
                    Auth::Bearer {
                        secret: "tok".into()
                    }
                )),
                Rules::Call(CallPurpose::Sync)
            ),
            Err(HttpError::Denied { .. })
        ));
        assert!(matches!(
            svc.check(
                &HttpRequest::post("https://public.example.org/data"),
                Rules::Send
            ),
            Err(HttpError::Denied { .. })
        ));

        // hosts_from_settings dynamically admits POST (under Send) to configured https/domain hosts,
        // ignores non-https/IP entries, and replaces previous hosts on reload.
        assert!(svc
            .check(
                &HttpRequest::post("https://tenant1.corp.example/api"),
                Rules::Send
            )
            .is_err());
        svc.set_hosts_from_settings(&serde_json::json!({
            "site_url": "https://tenant1.corp.example/base",
            "extra_hosts": ["extra.corp.example", "http://insecure.example", "127.0.0.1"]
        }));
        assert!(svc
            .check(
                &HttpRequest::post("https://tenant1.corp.example/api"),
                Rules::Send
            )
            .is_ok());
        assert!(svc
            .check(
                &HttpRequest::post("https://extra.corp.example/api"),
                Rules::Send
            )
            .is_ok());
        assert!(svc
            .check(
                &HttpRequest::post("https://insecure.example/api"),
                Rules::Send
            )
            .is_err());
        svc.set_hosts_from_settings(&serde_json::json!({
            "site_url": "https://tenant2.corp.example",
            "extra_hosts": []
        }));
        assert!(svc
            .check(
                &HttpRequest::post("https://tenant1.corp.example/api"),
                Rules::Send
            )
            .is_err());
        assert!(svc
            .check(
                &HttpRequest::post("https://tenant2.corp.example/api"),
                Rules::Send
            )
            .is_ok());
    }
}
