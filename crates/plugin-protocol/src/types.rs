use std::collections::HashSet;

use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::text::hidden;

const MAX_ITEMS: usize = 500;
const MAX_FIELDS_BYTES: usize = 64 * 1024;
const MAX_TITLE_CHARS: usize = 512;
const MAX_ID_BYTES: usize = 4 * 1024;
const MAX_CURSOR_BYTES: usize = 4 * 1024;
pub(crate) const MAX_URL_BYTES: usize = 4 * 1024;
const MAX_VERSION_BYTES: usize = 4 * 1024;

/// The most requests of an [`ActionPlan`]; it has at least one.
pub const MAX_PLAN_REQUESTS: usize = 10;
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

/// One record a plugin reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// One page of a sync. A page that breaks a limit or a shape rule
/// ([`SyncPage::validate`]) is refused as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// An absolute `http` or `https` URL with a host, written out plainly: no
/// spaces or control characters, which a URL parser would silently drop.
pub(crate) fn is_web_url(raw: &str) -> bool {
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    url::Url::parse(raw).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
    })
}

/// Blank: nothing is left once white space and [hidden](crate::text::hidden)
/// characters are set aside. The one rule for a plan's summary and a
/// required text input.
pub(crate) fn is_blank_text(text: &str) -> bool {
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
        if self.upserts.len() > MAX_ITEMS {
            return Err(ContractError::TooManyUpserts(self.upserts.len()));
        }
        if self.deletes.len() > MAX_ITEMS {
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
/// `Get` and `Head`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

/// How the host authenticates a request. The fields name secrets; the host injects the values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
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
}

mod base64_opt {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_ref().map(|b| STANDARD.encode(b)).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| STANDARD.decode(s).map_err(serde::de::Error::custom))
            .transpose()
    }
}

mod base64_bytes {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD.decode(s).map_err(serde::de::Error::custom)
    }
}

/// A request the host makes on the plugin's behalf ([`HostApi::http`]): the
/// plugin has no network of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: HttpMethod,
    /// An `https` address on port 443 of a host the manifest declares.
    pub url: String,
    /// Extra headers. Credential and connection headers (`Authorization`,
    /// `Cookie`, `Host` and the like) are refused here: a credential comes
    /// only from `auth`.
    pub headers: Vec<(String, String)>,
    /// At most 1 MiB; refused during a sync.
    #[serde(with = "base64_opt")]
    pub body: Option<Vec<u8>>,
    /// Which secret the host adds, by name. The plugin never sees its value.
    pub auth: Option<Auth>,
}

/// What came back for an [`HttpRequest`]. Redirects are not followed: a 3xx
/// answer is returned as it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// At most 5 MiB.
    #[serde(with = "base64_bytes")]
    pub body: Vec<u8>,
}

impl HttpResponse {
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
pub enum HttpError {
    /// The host refused the request (an address the manifest does not
    /// declare, a header or method it does not allow, too many requests in
    /// one call). The reason never holds a secret.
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
pub struct ActionRequest {
    /// The action's id, as the manifest declares it.
    pub action: String,
    /// The resource kind its target belongs to; `None` for an action that
    /// applies to none.
    pub resource: Option<String>,
    /// The record it is run on, as the daemon stores it; `None` for an
    /// action of scope `resource` or one of the plugin's own.
    pub target: Option<Item>,
    /// The inputs a person gave, checked against the action's declarations
    /// ([`ActionDecl::check_inputs`](crate::ActionDecl::check_inputs)): a
    /// JSON object.
    pub inputs: Value,
    /// The user's settings with the manifest's defaults filled in: a JSON
    /// object.
    pub settings: Value,
}

/// What one run of an action would send, and what a person approves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

impl ActionOutcome {
    /// `url` when it is an absolute http or https address by `Item.url`'s
    /// rule, with no user name or password, and at most 4 KiB. A user name
    /// makes an address read as one host and lead to another
    /// (`https://good.example@other.example/` goes to `other.example`).
    pub fn web_url(&self) -> Option<&str> {
        self.url.as_deref().filter(|url| {
            url.len() <= MAX_URL_BYTES
                && is_web_url(url)
                && url::Url::parse(url)
                    .is_ok_and(|u| u.username().is_empty() && u.password().is_none())
        })
    }

    /// [`Self::web_url`] as a URL parser writes it out: percent-encoded, so
    /// that no hidden or direction-changing character is kept raw, and at
    /// most 4 KiB written so. `None` when `web_url` gives none, or when the
    /// written-out URL is longer.
    pub fn kept_url(&self) -> Option<String> {
        let parsed = url::Url::parse(self.web_url()?).ok()?;
        Some(String::from(parsed)).filter(|url| url.len() <= MAX_URL_BYTES)
    }
}
