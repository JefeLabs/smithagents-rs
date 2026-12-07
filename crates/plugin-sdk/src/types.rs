use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::text::hidden;

/// The most upserts or deletes in one [`SyncPage`].
pub const MAX_PAGE_ITEMS: usize = 500;
/// The most bytes of an [`Item::fields`] JSON object.
pub const MAX_FIELDS_BYTES: usize = 64 * 1024;
/// The most characters of an [`Item::title`].
pub const MAX_TITLE_CHARS: usize = 512;
/// The most bytes of an [`Item::id`].
pub const MAX_ID_BYTES: usize = 4 * 1024;
/// The most bytes of a [`SyncPage::next_cursor`] or [`SyncRequest::cursor`].
pub const MAX_CURSOR_BYTES: usize = 4 * 1024;
/// The most bytes of an [`Item::url`] or [`ActionOutcome::url`].
pub const MAX_URL_BYTES: usize = 4 * 1024;
/// The most bytes of an [`Item::version`].
pub const MAX_VERSION_BYTES: usize = 4 * 1024;

/// The most requests of an [`ActionPlan`]; it has at least one.
pub const MAX_PLAN_REQUESTS: usize = 10;
/// The most requests in a single [`HostApi::http_batch`] call.
pub const MAX_BATCH_REQUESTS: usize = 25;
/// The most header entries in [`Auth::Headers`].
pub const MAX_HEADER_AUTH: usize = 4;
/// The most details of an [`ActionPlan`].
pub const MAX_PLAN_DETAILS: usize = 20;
/// The most bytes of a plan's summary, and of each of its details.
pub const MAX_PLAN_TEXT_BYTES: usize = 4096;
/// The most bytes of a plan's request bodies, all of them together.
pub const MAX_PLAN_BODY_BYTES: usize = 1024 * 1024;
/// The most bytes of each planned request's URL.
pub const MAX_PLAN_URL_BYTES: usize = 4096;
/// The most bytes of a plan's `source_version`.
pub const MAX_SOURCE_VERSION_BYTES: usize = 4096;
/// The most headers of each planned request.
pub const MAX_PLAN_HEADERS: usize = 32;
/// The most bytes of each planned request's headers, names and values
/// together.
pub const MAX_PLAN_HEADER_BYTES: usize = 8 * 1024;

/// One sync call: which resource to fetch, from which cursor, with which settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SyncRequest {
    /// The kind of resource to list, as the manifest declares it.
    pub resource: String,
    /// The `next_cursor` of this plugin's last page for the resource, also
    /// when that page was `done`; `None` when there has been none. It can
    /// have been written under older settings: a plugin must accept that,
    /// for instance by noticing it no longer fits and starting over.
    pub cursor: Option<String>,
    /// The user's settings with the manifest's defaults filled in: a JSON
    /// object.
    pub settings: Value,
}

impl SyncRequest {
    /// Builds a sync request for `resource` with optional `cursor` and `settings`.
    pub fn new(resource: impl Into<String>, cursor: Option<String>, settings: Value) -> Self {
        Self {
            resource: resource.into(),
            cursor,
            settings,
        }
    }
}

/// One record a plugin reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Item {
    /// What identifies the record within its resource: not empty, at most
    /// 4 KiB, and once per page.
    pub id: String,
    /// At most 512 characters.
    pub title: String,
    /// Where the record can be opened: an absolute `http` or `https` URL
    /// with a host, written plainly (no spaces or control characters), at
    /// most 4 KiB.
    pub url: Option<String>,
    /// When the record last changed, if the source says.
    pub updated_at: Option<DateTime<Utc>>,
    /// Any string that changes when the record does; at most 4 KiB.
    pub version: Option<String>,
    /// Whatever else the plugin reports: a JSON object of at most 64 KiB.
    pub fields: Value,
}

impl Item {
    /// Builds an item with `id` and `title`, no URL/timestamp/version, and empty `fields` (`{}`).
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            url: None,
            updated_at: None,
            version: None,
            fields: Value::Object(Map::new()),
        }
    }

    /// Sets [`Item::url`].
    #[must_use]
    pub fn with_url(mut self, url: Option<String>) -> Self {
        self.url = url;
        self
    }

    /// Sets [`Item::updated_at`].
    #[must_use]
    pub fn with_updated_at(mut self, updated_at: Option<DateTime<Utc>>) -> Self {
        self.updated_at = updated_at;
        self
    }

    /// Sets [`Item::version`].
    #[must_use]
    pub fn with_version(mut self, version: Option<String>) -> Self {
        self.version = version;
        self
    }

    /// Sets [`Item::fields`].
    #[must_use]
    pub fn with_fields(mut self, fields: Value) -> Self {
        self.fields = fields;
        self
    }
}

/// One page of a sync. A page that breaks a limit or a shape rule
/// ([`SyncPage::validate`]) is refused as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SyncPage {
    /// Items to insert or replace: at most 500.
    pub upserts: Vec<Item>,
    /// Ids of items to remove: at most 500.
    pub deletes: Vec<String>,
    /// Kept by the daemon and passed back as [`SyncRequest::cursor`] on the
    /// next call, also after a `done` page: a plugin can keep what it needs
    /// between listings there. `None` starts over. At most 4 KiB. A page
    /// that is not `done` and returns the cursor it was given makes no
    /// progress, which ends the run with an error.
    pub next_cursor: Option<String>,
    /// The listing is finished: the run ends, and the next run, one interval
    /// later, begins a new listing.
    pub done: bool,
    /// With `done`: this listing was the whole truth, so the daemon deletes
    /// every stored item of the resource that no page of it returned. Set it
    /// only when the plugin really listed everything. A listing whose
    /// beginning the daemon did not see deletes nothing, whatever this says.
    pub snapshot_complete: bool,
}

impl SyncPage {
    /// Builds a page with `upserts`, empty `deletes`, no cursor, `done = false`,
    /// `snapshot_complete = false`.
    pub fn new(upserts: Vec<Item>) -> Self {
        Self {
            upserts,
            deletes: Vec::new(),
            next_cursor: None,
            done: false,
            snapshot_complete: false,
        }
    }

    /// Builds an empty final page (`done = true`).
    pub fn empty_done(snapshot_complete: bool) -> Self {
        Self {
            upserts: Vec::new(),
            deletes: Vec::new(),
            next_cursor: None,
            done: true,
            snapshot_complete,
        }
    }

    /// Sets [`SyncPage::deletes`].
    #[must_use]
    pub fn with_deletes(mut self, deletes: Vec<String>) -> Self {
        self.deletes = deletes;
        self
    }

    /// Sets [`SyncPage::next_cursor`].
    #[must_use]
    pub fn with_next_cursor(mut self, next_cursor: Option<String>) -> Self {
        self.next_cursor = next_cursor;
        self
    }

    /// Sets [`SyncPage::done`].
    #[must_use]
    pub fn with_done(mut self, done: bool) -> Self {
        self.done = done;
        self
    }

    /// Sets [`SyncPage::snapshot_complete`].
    #[must_use]
    pub fn with_snapshot_complete(mut self, snapshot_complete: bool) -> Self {
        self.snapshot_complete = snapshot_complete;
        self
    }
}

/// A page that breaks the contract's size or shape limits.
///
/// A later build may refuse a page for a reason this one does not have: the
/// set of variants can grow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ContractError {
    #[error("too many upserts: {0} (at most 500)")]
    TooManyUpserts(usize),
    #[error("too many deletes: {0} (at most 500)")]
    TooManyDeletes(usize),
    #[error("item {0}: fields larger than 64 KiB")]
    FieldsTooLarge(String),
    #[error("item {0}: fields is not an object")]
    FieldsNotObject(String),
    #[error("item {0}: title longer than 512 characters")]
    TitleTooLong(String),
    #[error("item {0}: url longer than 4 KiB")]
    UrlTooLong(String),
    #[error("item {0}: url is not an absolute http or https URL")]
    BadUrl(String),
    #[error("item {0}: version longer than 4 KiB")]
    VersionTooLong(String),
    #[error("duplicate id {0}")]
    DuplicateId(String),
    #[error("empty id")]
    EmptyId,
    #[error("id longer than 4 KiB")]
    IdTooLong,
    #[error("cursor longer than 4 KiB")]
    CursorTooLong,
    #[error("the plan's summary is blank")]
    NoPlanSummary,
    #[error("plan requests: {0} (1 to {max})", max = MAX_PLAN_REQUESTS)]
    PlanRequests(usize),
    #[error("too many plan details: {0} (at most {max})", max = MAX_PLAN_DETAILS)]
    TooManyPlanDetails(usize),
    #[error("the plan's summary or a detail is longer than {} KiB", MAX_PLAN_TEXT_BYTES / 1024)]
    PlanTextTooLong,
    #[error("the plan's request bodies are larger than {} MiB together", MAX_PLAN_BODY_BYTES / (1024 * 1024))]
    PlanBodiesTooLarge,
    #[error("a planned request's url is longer than {} KiB", MAX_PLAN_URL_BYTES / 1024)]
    PlanUrlTooLong,
    #[error("the plan's source_version is longer than {} KiB", MAX_SOURCE_VERSION_BYTES / 1024)]
    SourceVersionTooLong,
    #[error("a planned request has too many headers: {0} (at most {max})", max = MAX_PLAN_HEADERS)]
    TooManyPlanHeaders(usize),
    #[error("a planned request's headers are larger than {} KiB, names and values together", MAX_PLAN_HEADER_BYTES / 1024)]
    PlanHeadersTooLarge,
}

impl ContractError {
    /// A fixed sentence for this error that quotes no id, count, or text from
    /// the payload.
    pub fn fixed_sentence(&self) -> &'static str {
        match self {
            ContractError::TooManyUpserts(_) => "the page has more than 500 upserts",
            ContractError::TooManyDeletes(_) => "the page has more than 500 deletes",
            ContractError::FieldsTooLarge(_) => "an item's fields are larger than 64 KiB",
            ContractError::FieldsNotObject(_) => "an item's fields is not an object",
            ContractError::TitleTooLong(_) => "an item's title is longer than 512 characters",
            ContractError::UrlTooLong(_) => "an item's url is longer than 4 KiB",
            ContractError::BadUrl(_) => {
                "an item's url is not an absolute http or https URL with a host, without spaces or control characters"
            }
            ContractError::VersionTooLong(_) => "an item's version is longer than 4 KiB",
            ContractError::DuplicateId(_) => "an id is repeated in the page",
            ContractError::EmptyId => "an item has an empty id",
            ContractError::IdTooLong => "an id is longer than 4 KiB",
            ContractError::CursorTooLong => "the next_cursor is longer than 4 KiB",
            _ => "a limit of the contract",
        }
    }
}

/// Splits an absolute `http://` or `https://` URL (with no whitespace or
/// control characters) into `(lowercase_scheme, authority, rest)`.
fn split_web_url(raw: &str) -> Option<(&'static str, &str, &str)> {
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, after_scheme) = if raw.len() >= 8 && raw[..8].eq_ignore_ascii_case("https://") {
        ("https", &raw[8..])
    } else if raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("http://") {
        ("http", &raw[7..])
    } else {
        return None;
    };
    let end_auth = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..end_auth];
    let rest = &after_scheme[end_auth..];
    if authority.is_empty() {
        return None;
    }
    let hostport = match authority.rsplit_once('@') {
        Some((_, hp)) => hp,
        None => authority,
    };
    if !is_valid_hostport(hostport) {
        return None;
    }
    Some((scheme, authority, rest))
}

fn is_valid_hostport(hostport: &str) -> bool {
    if hostport.is_empty() {
        return false;
    }
    if let Some(after_bracket) = hostport.strip_prefix('[') {
        let Some((ipv6, suffix)) = after_bracket.split_once(']') else {
            return false;
        };
        if ipv6.is_empty()
            || !ipv6
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
        {
            return false;
        }
        return suffix.is_empty()
            || suffix
                .strip_prefix(':')
                .is_some_and(|p| p.is_empty() || p.parse::<u16>().is_ok());
    }
    let (host, port) = match hostport.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hostport, None),
    };
    if host.is_empty() {
        return false;
    }
    if let Some(p) = port {
        if !p.is_empty() && p.parse::<u16>().is_err() {
            return false;
        }
    }
    true
}

/// An absolute `http` or `https` URL with a host, written out plainly: no
/// spaces or control characters, which a URL parser would silently drop.
pub fn is_web_url(raw: &str) -> bool {
    split_web_url(raw).is_some()
}

/// Blank: nothing is left once white space and [hidden](crate::text::hidden)
/// characters are set aside. The one rule for a plan's summary and a
/// required text input.
pub fn is_blank_text(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || hidden(c))
}

fn check_id(id: &str) -> Result<(), ContractError> {
    if id.is_empty() {
        Err(ContractError::EmptyId)
    } else if id.len() > MAX_ID_BYTES {
        Err(ContractError::IdTooLong)
    } else {
        Ok(())
    }
}

impl SyncPage {
    /// Checks the page against the contract's limits and shape rules.
    ///
    /// # Errors
    ///
    /// The first rule the page breaks: more than 500 upserts or deletes; a
    /// cursor, id, url or version over 4 KiB; an empty or repeated id; a
    /// title over 512 characters; a url that is not a plain absolute `http`
    /// or `https` address; `fields` that is not an object or exceeds 64 KiB.
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.upserts.len() > MAX_PAGE_ITEMS {
            return Err(ContractError::TooManyUpserts(self.upserts.len()));
        }
        if self.deletes.len() > MAX_PAGE_ITEMS {
            return Err(ContractError::TooManyDeletes(self.deletes.len()));
        }
        if self
            .next_cursor
            .as_ref()
            .is_some_and(|c| c.len() > MAX_CURSOR_BYTES)
        {
            return Err(ContractError::CursorTooLong);
        }
        let mut seen = HashSet::new();
        for item in &self.upserts {
            check_id(&item.id)?;
            if !seen.insert(item.id.as_str()) {
                return Err(ContractError::DuplicateId(item.id.clone()));
            }
            if item.title.chars().count() > MAX_TITLE_CHARS {
                return Err(ContractError::TitleTooLong(item.id.clone()));
            }
            if let Some(url) = &item.url {
                if url.len() > MAX_URL_BYTES {
                    return Err(ContractError::UrlTooLong(item.id.clone()));
                }
                if !is_web_url(url) {
                    return Err(ContractError::BadUrl(item.id.clone()));
                }
            }
            if item
                .version
                .as_ref()
                .is_some_and(|v| v.len() > MAX_VERSION_BYTES)
            {
                return Err(ContractError::VersionTooLong(item.id.clone()));
            }
            if !item.fields.is_object() {
                return Err(ContractError::FieldsNotObject(item.id.clone()));
            }
            // Serialising a `Value` cannot fail.
            let size = serde_json::to_vec(&item.fields).map_or(usize::MAX, |v| v.len());
            if size > MAX_FIELDS_BYTES {
                return Err(ContractError::FieldsTooLarge(item.id.clone()));
            }
        }
        let mut seen = HashSet::new();
        for id in &self.deletes {
            check_id(id)?;
            if !seen.insert(id.as_str()) {
                return Err(ContractError::DuplicateId(id.clone()));
            }
        }
        Ok(())
    }
}

/// Why a sync failed, as the plugin reports it. Each variant tells the
/// daemon what to do next, so choose the one that fits. A message is shown
/// to the user and must not hold a secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum PluginError {
    /// The source refused the credentials. The daemon shows the plugin as
    /// needing sign-in, drops the secret values it cached for it, and stops
    /// its runs until the settings change or the user asks for a sync.
    #[error("auth: {message}")]
    Auth { message: String },
    /// The source asked to wait. The next run waits for the longer of
    /// `retry_after_secs` and the resource's interval.
    #[error("rate limited, retry in {retry_after_secs}s: {message}")]
    RateLimited {
        retry_after_secs: u32,
        message: String,
    },
    /// The settings are wrong: the plugin waits for new ones.
    #[error("settings: {message}")]
    Settings { message: String },
    /// A request failed in a way that may pass. The run fails and is tried
    /// again with a back-off from 30 seconds, doubling, up to 30 minutes.
    #[error("http: {message}")]
    Http { message: String },
    /// Anything else; retried like [`PluginError::Http`].
    #[error("{message}")]
    Other { message: String },
    /// In an action (contract 2): the service, or the plugin, will not do
    /// it as asked, for a reason a person can act on, such as a locked
    /// issue. The run ends refused and nothing more is sent. From a sync it
    /// is retried like [`PluginError::Other`].
    #[error("refused: {message}")]
    Refused { message: String },
    /// In an action (contract 2): what the action was planned on has
    /// changed, such as an issue closed meanwhile. From a plan the daemon
    /// asked for again it means nothing was sent; after something was sent
    /// it ends the run. From a sync it is retried like
    /// [`PluginError::Other`].
    #[error("conflict: {message}")]
    Conflict { message: String },
}

/// The method of an [`HttpRequest`]. During a sync the host allows only
/// `Get` and `Head` (and `Post` only when declared under `[[sync_post]]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

/// One named header filled from a secret in [`Auth::Headers`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HeaderAuth {
    pub name: String,
    pub secret: String,
}

impl HeaderAuth {
    /// Builds a [`HeaderAuth`] naming `name` filled from `secret`.
    pub fn new(name: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            secret: secret.into(),
        }
    }
}

/// How the host authenticates a request. The fields name secrets; the host injects the values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Auth {
    /// `Authorization: Bearer <value of secret>`.
    Bearer { secret: String },
    /// `Authorization: Basic`, from the values of two secrets.
    Basic {
        user_secret: String,
        password_secret: String,
    },
    /// The header `name` with the value of `secret`.
    Header { name: String, secret: String },
    /// Multiple named headers (up to [`MAX_HEADER_AUTH`]), each filled from its secret.
    Headers { headers: Vec<HeaderAuth> },
    /// AWS Signature Version 4 request signing computed by the host.
    AwsSigV4 {
        access_key_secret: String,
        secret_key_secret: String,
        session_token_secret: Option<String>,
        region: String,
        service: String,
    },
}

mod b64 {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(input: &[u8]) -> String {
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = u32::from(chunk[0]);
            let b1 = chunk.get(1).copied().map_or(0, u32::from);
            let b2 = chunk.get(2).copied().map_or(0, u32::from);
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(char::from(TABLE[((triple >> 18) & 0x3f) as usize]));
            out.push(char::from(TABLE[((triple >> 12) & 0x3f) as usize]));
            if chunk.len() > 1 {
                out.push(char::from(TABLE[((triple >> 6) & 0x3f) as usize]));
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(char::from(TABLE[(triple & 0x3f) as usize]));
            } else {
                out.push('=');
            }
        }
        out
    }

    fn val(b: u8) -> Result<u32, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(u32::from(b - b'A')),
            b'a'..=b'z' => Ok(u32::from(b - b'a' + 26)),
            b'0'..=b'9' => Ok(u32::from(b - b'0' + 52)),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("invalid base64 character"),
        }
    }

    pub fn decode(input: &str) -> Result<Vec<u8>, &'static str> {
        let bytes = input.as_bytes();
        let (chunks, rem) = bytes.as_chunks::<4>();
        if !rem.is_empty() {
            return Err("invalid base64 length");
        }
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(chunks.len() * 3);
        let last_idx = chunks.len() - 1;
        for (idx, chunk) in chunks.iter().enumerate() {
            let is_last = idx == last_idx;
            let pad2 = is_last && chunk[2] == b'=' && chunk[3] == b'=';
            let pad1 = is_last && !pad2 && chunk[3] == b'=';
            if !is_last && chunk.contains(&b'=') {
                return Err("unexpected base64 padding");
            }
            let a = val(chunk[0])?;
            let b = val(chunk[1])?;
            if pad2 {
                if b & 0x0f != 0 {
                    return Err("non-canonical base64 trailing bits");
                }
                out.push(((a << 2) | (b >> 4)) as u8);
            } else if pad1 {
                let c = val(chunk[2])?;
                if c & 0x03 != 0 {
                    return Err("non-canonical base64 trailing bits");
                }
                let triple = (a << 18) | (b << 12) | (c << 6);
                out.push((triple >> 16) as u8);
                out.push((triple >> 8) as u8);
            } else {
                let c = val(chunk[2])?;
                let d = val(chunk[3])?;
                let triple = (a << 18) | (b << 12) | (c << 6) | d;
                out.push((triple >> 16) as u8);
                out.push((triple >> 8) as u8);
                out.push(triple as u8);
            }
        }
        Ok(out)
    }
}

mod base64_opt {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_ref().map(|b| b64::encode(b)).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| b64::decode(&s).map_err(serde::de::Error::custom))
            .transpose()
    }
}

mod base64_bytes {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&b64::encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        b64::decode(&s).map_err(serde::de::Error::custom)
    }
}

/// A request the host makes on the plugin's behalf ([`HostApi::http`]): the
/// plugin has no network of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HttpRequest {
    pub method: HttpMethod,
    /// An `https` address on port 443 of a host the manifest declares.
    pub url: String,
    /// Extra headers. Credential and connection headers (`Authorization`,
    /// `Cookie`, `Host` and the like) are refused here: a credential comes
    /// only from `auth`.
    pub headers: Vec<(String, String)>,
    /// At most 1 MiB; refused during a sync unless `[[sync_post]]` permits it.
    #[serde(with = "base64_opt")]
    pub body: Option<Vec<u8>>,
    /// Which secret the host adds, by name. The plugin never sees its value.
    pub auth: Option<Auth>,
}

impl HttpRequest {
    /// Builds an [`HttpRequest`] with empty headers, no body, and no auth.
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            auth: None,
        }
    }

    /// Builds a `GET` request.
    pub fn get(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Get, url)
    }

    /// Builds a `HEAD` request.
    pub fn head(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Head, url)
    }

    /// Builds a `POST` request.
    pub fn post(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Post, url)
    }

    /// Replaces [`HttpRequest::headers`].
    #[must_use]
    pub fn with_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.headers = headers;
        self
    }

    /// Appends one header pair to [`HttpRequest::headers`].
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sets [`HttpRequest::body`].
    #[must_use]
    pub fn with_body(mut self, body: Option<Vec<u8>>) -> Self {
        self.body = body;
        self
    }

    /// Sets [`HttpRequest::auth`].
    #[must_use]
    pub fn with_auth(mut self, auth: Option<Auth>) -> Self {
        self.auth = auth;
        self
    }
}

/// What came back for an [`HttpRequest`]. Redirects are not followed: a 3xx
/// answer is returned as it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// At most 5 MiB.
    #[serde(with = "base64_bytes")]
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Builds an [`HttpResponse`].
    pub fn new(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }

    /// The first header named `name`, ignoring case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Why the host made no request, or got no answer, for an [`HttpRequest`].
/// A status such as 404 or 500 is not an error: it is an [`HttpResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum HttpError {
    /// The host refused the request (an address the manifest does not
    /// declare, a header or method it does not allow, too many requests in
    /// one call). The reason never holds a secret. During a sync it is also
    /// what an answer to a read with a credential is when its body came
    /// encoded, which the host cannot mask; the reason says so and never
    /// holds a header's value.
    #[error("denied: {reason}")]
    Denied { reason: String },
    /// The secret `auth` names has no value: the user has not signed in.
    #[error("secret missing: {key}")]
    SecretMissing { key: String },
    /// No answer within 30 seconds.
    #[error("timeout")]
    Timeout,
    /// The answer's body is over 5 MiB.
    #[error("response too large")]
    TooLarge,
    /// The connection failed.
    #[error("transport: {message}")]
    Transport { message: String },
}

/// How much a line a plugin logs ([`HostApi::log`]) matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// What the host offers a plugin during a call. Hosts implement it; a
/// plugin only calls it.
pub trait HostApi {
    /// Makes one request and returns the answer, whatever its status. At
    /// most 50 requests per call into the plugin.
    ///
    /// # Errors
    ///
    /// [`HttpError`] when the host refuses the request or no answer comes;
    /// see its variants.
    fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError>;

    /// Executes a batch of up to [`MAX_BATCH_REQUESTS`] requests, returning one
    /// result per request in the input order. Default implementation runs each
    /// request sequentially through [`HostApi::http`].
    fn http_batch(&self, reqs: Vec<HttpRequest>) -> Vec<Result<HttpResponse, HttpError>> {
        reqs.into_iter().map(|req| self.http(req)).collect()
    }

    /// Writes one line to the daemon's log, under the plugin's name. The
    /// host cleans the text and caps how much one call may log; never log
    /// a secret.
    fn log(&self, level: LogLevel, message: &str);
}

/// What a plugin implements.
pub trait Plugin: Send + Sync {
    /// Returns one page of `req.resource`, starting at `req.cursor`. The
    /// daemon calls again with the page's `next_cursor` until a page is
    /// `done`, at most 20 pages per run. The network is reached only
    /// through `host`.
    ///
    /// A call must answer within 60 seconds, and a WebAssembly plugin also
    /// within 10 seconds of its own CPU time. A call that does not, or that
    /// panics, fails the run, which is tried again later.
    ///
    /// Both `WasmRuntime` and `LinkedRuntime` map [`PluginError::Refused`]
    /// and [`PluginError::Conflict`] returned from `sync()` to the same
    /// retry-with-backoff behavior as [`PluginError::Other`] (Contract 1 WIT
    /// has no refusal or conflict error variants).
    ///
    /// # Errors
    ///
    /// A [`PluginError`] whose variant says what the daemon should do next:
    /// ask the user to sign in, wait, ask for new settings, or try again.
    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError>;

    /// Whether this plugin implements Contract 2 actions ([`Self::plan_action`]
    /// and [`Self::complete_action`]). Defaults to `false`, so an in-process
    /// [`Plugin`] that does not override it yields the same missing-actions
    /// contract error as a Contract 1 WebAssembly component.
    fn supports_actions(&self) -> bool {
        false
    }

    /// Plans one run of the action `req.action` (contract 2): what the
    /// daemon will send, and the summary and details a person approves. It
    /// sends nothing that changes anything itself: during this call the
    /// host allows only reads, as during a sync. The daemon calls it again
    /// before it sends an approved plan, and sends nothing when the plan
    /// no longer [sends the same](ActionPlan::sends_the_same). A plan that
    /// breaks a limit ([`ActionPlan::validate`]) is refused.
    ///
    /// By default the plugin carries out no actions.
    ///
    /// # Errors
    ///
    /// A [`PluginError`]: [`PluginError::Refused`] when the action cannot be
    /// done as asked, [`PluginError::Conflict`] when its target changed, or
    /// any other variant as for a sync. The default is
    /// [`PluginError::Other`] with [`NO_ACTIONS`].
    fn plan_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
    ) -> Result<ActionPlan, PluginError> {
        let _ = (host, req);
        Err(PluginError::Other {
            message: NO_ACTIONS.into(),
        })
    }

    /// Reads the answers to `plan`'s requests, which the daemon sent in
    /// order (contract 2), and says what came of the run. `responses` has
    /// one answer for each request handed to the service; the daemon stops
    /// at the first that is not 2xx, so after a refusal it is the last.
    /// During this call the host allows only reads, and masks what it
    /// added for the credential in each answer it hands on.
    ///
    /// It is not called when the daemon has no answer to give it for a
    /// request it handed over: the request was answered with a redirect
    /// (which is not followed), got no answer in time or over a connection
    /// that broke, or was answered with more than the daemon reads. The
    /// run then fails with the daemon's own sentence, which says that the
    /// service may have acted on the request.
    ///
    /// Once every answer is 2xx the service accepted the plan: answer an
    /// outcome, also for a 2xx status the plugin did not expect. An error
    /// then would end the run `failed` after the write was done, which
    /// invites sending it a second time.
    ///
    /// By default the plugin carries out no actions.
    ///
    /// # Errors
    ///
    /// As [`Plugin::plan_action`]'s: [`PluginError::Refused`] when the
    /// service refused the action, [`PluginError::Conflict`] when it found
    /// the target changed.
    fn complete_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
        plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, PluginError> {
        let _ = (host, req, plan, responses);
        Err(PluginError::Other {
            message: NO_ACTIONS.into(),
        })
    }
}

/// What [`Plugin::plan_action`] and [`Plugin::complete_action`] answer, by
/// default, a plugin that carries out no actions.
pub const NO_ACTIONS: &str = "this plugin carries out no actions";

/// One run of an action, as the plugin is asked to plan it and to read its
/// answers (contract 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActionRequest {
    /// The action's id, as the manifest declares it.
    pub action: String,
    /// The resource kind its target belongs to; `None` for an action that
    /// applies to none.
    pub resource: Option<String>,
    /// The record it is run on, as the daemon stores it; `None` for an
    /// action of scope `resource` or one of the plugin's own.
    pub target: Option<Item>,
    /// The inputs a person gave, checked against the action's declarations:
    /// a JSON object.
    pub inputs: Value,
    /// The user's settings with the manifest's defaults filled in: a JSON
    /// object.
    pub settings: Value,
}

impl ActionRequest {
    /// Builds an [`ActionRequest`] with `resource = None` and `target = None`.
    pub fn new(action: impl Into<String>, inputs: Value, settings: Value) -> Self {
        Self {
            action: action.into(),
            resource: None,
            target: None,
            inputs,
            settings,
        }
    }

    /// Sets [`ActionRequest::resource`].
    #[must_use]
    pub fn with_resource(mut self, resource: Option<String>) -> Self {
        self.resource = resource;
        self
    }

    /// Sets [`ActionRequest::target`].
    #[must_use]
    pub fn with_target(mut self, target: Option<Item>) -> Self {
        self.target = target;
        self
    }
}

/// What one run of an action would send, and what a person approves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActionPlan {
    /// One line saying what the run does; not blank, at most 4 KiB.
    pub summary: String,
    /// More lines a person reads before approving: at most 20, each at
    /// most 4 KiB.
    pub details: Vec<String>,
    /// What the daemon sends, in order, once the run is approved: 1 to 10,
    /// each URL at most 4 KiB, each with at most 32 headers of at most
    /// 8 KiB together, the bodies at most 1 MiB together. A request names
    /// its secret by key ([`HttpRequest::auth`]); the host adds the value
    /// only as it sends.
    ///
    /// Each request must also pass the rules a sync's request does (a host
    /// the manifest declares, `https` on port 443, no header a plugin may
    /// not set); the daemon fails a run whose plan holds a request that
    /// breaks them when it plans it, and sends nothing.
    pub requests: Vec<HttpRequest>,
    /// What the plugin saw of the target when it planned, such as its
    /// `updated_at`; at most 4 KiB. A plan asked for again with another
    /// one does not send the same.
    pub source_version: Option<String>,
}

impl ActionPlan {
    /// Builds an [`ActionPlan`] with empty `details` and `source_version = None`.
    pub fn new(summary: impl Into<String>, requests: Vec<HttpRequest>) -> Self {
        Self {
            summary: summary.into(),
            details: Vec::new(),
            requests,
            source_version: None,
        }
    }

    /// Sets [`ActionPlan::details`].
    #[must_use]
    pub fn with_details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }

    /// Sets [`ActionPlan::source_version`].
    #[must_use]
    pub fn with_source_version(mut self, source_version: Option<String>) -> Self {
        self.source_version = source_version;
        self
    }

    /// Checks the plan against the contract's limits.
    ///
    /// # Errors
    ///
    /// The first rule the plan breaks, counts and sizes first so that no
    /// more is read than the limits allow: fewer than 1 or more than 10
    /// requests; more than 20 details; a request with more than 32
    /// headers, or with headers over 8 KiB, names and values together; a
    /// summary or detail over 4 KiB; a summary that is blank (white space
    /// and [hidden](crate::text::hidden) characters only); request bodies
    /// over 1 MiB together; a request URL over 4 KiB; a `source_version`
    /// over 4 KiB.
    pub fn validate(&self) -> Result<(), ContractError> {
        if !(1..=MAX_PLAN_REQUESTS).contains(&self.requests.len()) {
            return Err(ContractError::PlanRequests(self.requests.len()));
        }
        if self.details.len() > MAX_PLAN_DETAILS {
            return Err(ContractError::TooManyPlanDetails(self.details.len()));
        }
        if let Some(r) = self
            .requests
            .iter()
            .find(|r| r.headers.len() > MAX_PLAN_HEADERS)
        {
            return Err(ContractError::TooManyPlanHeaders(r.headers.len()));
        }
        if self.requests.iter().any(|r| {
            r.headers
                .iter()
                .map(|(name, value)| name.len() + value.len())
                .sum::<usize>()
                > MAX_PLAN_HEADER_BYTES
        }) {
            return Err(ContractError::PlanHeadersTooLarge);
        }
        if std::iter::once(&self.summary)
            .chain(&self.details)
            .any(|text| text.len() > MAX_PLAN_TEXT_BYTES)
        {
            return Err(ContractError::PlanTextTooLong);
        }
        if is_blank_text(&self.summary) {
            return Err(ContractError::NoPlanSummary);
        }
        let bodies: usize = self
            .requests
            .iter()
            .filter_map(|r| r.body.as_ref())
            .map(Vec::len)
            .sum();
        if bodies > MAX_PLAN_BODY_BYTES {
            return Err(ContractError::PlanBodiesTooLarge);
        }
        if self
            .requests
            .iter()
            .any(|r| r.url.len() > MAX_PLAN_URL_BYTES)
        {
            return Err(ContractError::PlanUrlTooLong);
        }
        if self
            .source_version
            .as_ref()
            .is_some_and(|v| v.len() > MAX_SOURCE_VERSION_BYTES)
        {
            return Err(ContractError::SourceVersionTooLong);
        }
        Ok(())
    }

    /// The same requests (method, URL, headers, body, auth) and
    /// source_version. The summary and details are what a person reads,
    /// not what is sent: a change to them alone sends the same.
    pub fn sends_the_same(&self, other: &ActionPlan) -> bool {
        self.requests == other.requests && self.source_version == other.source_version
    }
}

/// What came of a run, as the plugin reads the answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActionOutcome {
    /// What a person is told, such as "Commented on octo-org/widgets#7".
    pub message: String,
    /// Where the result can be opened; shown only as [`ActionOutcome::web_url`]
    /// gives it.
    pub url: Option<String>,
    /// The resource kinds to sync again, since the run changed them; a
    /// kind the plugin does not declare is not read.
    pub sync: Vec<String>,
}

fn push_pct_encoded(out: &mut String, s: &str, keep: impl Fn(u8) -> bool) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in s.as_bytes() {
        if keep(b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0f) as usize]));
        }
    }
}

fn normalise_authority(scheme: &str, authority: &str) -> String {
    let default_port = if scheme == "https" { "443" } else { "80" };
    if let Some(after_bracket) = authority.strip_prefix('[') {
        if let Some((ip, suffix)) = after_bracket.split_once(']') {
            let mut out = format!("[{}]", ip.to_ascii_lowercase());
            if let Some(port) = suffix.strip_prefix(':') {
                if !port.is_empty() && port != default_port {
                    out.push(':');
                    out.push_str(port);
                }
            }
            return out;
        }
    }
    match authority.split_once(':') {
        Some((host, port)) if !port.is_empty() && port != default_port => {
            format!("{}:{port}", host.to_ascii_lowercase())
        }
        Some((host, _)) => host.to_ascii_lowercase(),
        None => authority.to_ascii_lowercase(),
    }
}

impl ActionOutcome {
    /// Builds an [`ActionOutcome`] with `url = None` and empty `sync`.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            url: None,
            sync: Vec::new(),
        }
    }

    /// Sets [`ActionOutcome::url`].
    #[must_use]
    pub fn with_url(mut self, url: Option<String>) -> Self {
        self.url = url;
        self
    }

    /// Sets [`ActionOutcome::sync`].
    #[must_use]
    pub fn with_sync(mut self, sync: Vec<String>) -> Self {
        self.sync = sync;
        self
    }

    /// `url` when it is an absolute http or https address by `Item.url`'s
    /// rule, with no user name or password, and at most 4 KiB. A user name
    /// makes an address read as one host and lead to another
    /// (`https://good.example@other.example/` goes to `other.example`).
    pub fn web_url(&self) -> Option<&str> {
        self.url.as_deref().filter(|url| {
            url.len() <= MAX_URL_BYTES
                && split_web_url(url).is_some_and(|(_, auth, _)| !auth.contains('@'))
        })
    }

    /// [`Self::web_url`] in normalised, percent-encoded form so that no hidden
    /// or direction-changing character is kept raw, and at most 4 KiB written
    /// so. `None` when `web_url` gives none, or when the written-out URL is
    /// longer.
    pub fn kept_url(&self) -> Option<String> {
        let raw = self.web_url()?;
        let (scheme, authority, rest) = split_web_url(raw)?;
        let mut out = String::with_capacity(raw.len());
        out.push_str(scheme);
        out.push_str("://");
        out.push_str(&normalise_authority(scheme, authority));

        let (path_and_query, fragment) = match rest.split_once('#') {
            Some((pq, frag)) => (pq, Some(frag)),
            None => (rest, None),
        };
        let (path, query) = match path_and_query.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (path_and_query, None),
        };
        if path.is_empty() {
            out.push('/');
        } else {
            push_pct_encoded(&mut out, path, |b| {
                b.is_ascii_graphic()
                    && !matches!(b, b'"' | b'#' | b'<' | b'>' | b'?' | b'`' | b'{' | b'}')
            });
        }
        if let Some(q) = query {
            out.push('?');
            push_pct_encoded(&mut out, q, |b| {
                b.is_ascii_graphic() && !matches!(b, b'"' | b'#' | b'<' | b'>')
            });
        }
        if let Some(f) = fragment {
            out.push('#');
            push_pct_encoded(&mut out, f, |b| {
                b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'`')
            });
        }
        Some(out).filter(|url| url.len() <= MAX_URL_BYTES)
    }
}
