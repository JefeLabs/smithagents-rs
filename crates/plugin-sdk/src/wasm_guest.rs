//! The guest side of the WebAssembly contract: bindings for `wit/plugin.wit`
//! (its world `plugin-v3`) and the adapters behind
//! [`export_wasm_plugin!`](crate::export_wasm_plugin).
//!
//! JSON travels as strings and times as RFC 3339 strings; the adapters turn
//! them into the contract's types, so a plugin is the same [`Plugin`] in
//! every host mode. A component built this way imports the `host-v3`
//! interface, so it loads only on a daemon whose linker has `host-v3`.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

use crate::types::{
    ActionOutcome, ActionPlan, ActionRequest, Auth, HeaderAuth, HostApi, HttpError, HttpMethod,
    HttpRequest, HttpResponse, Item, LogLevel, Plugin, PluginError, SyncPage, SyncRequest,
};

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit/plugin.wit",
        world: "plugin-v3",
        pub_export_macro: true,
        export_macro_name: "export",
    });
}

use bindings::smithagents::plugin::{
    actions_v3 as wit_actions, host_v3 as host, types as wit, types_v3 as wit_v3,
};

#[doc(hidden)]
pub use bindings::Guest;
#[doc(hidden)]
pub use wit::HttpResponse as WitHttpResponse;
#[doc(hidden)]
pub use wit::{
    PluginError as WitPluginError, SyncPage as WitSyncPage, SyncRequest as WitSyncRequest,
};
#[doc(hidden)]
pub use wit_actions::{
    ActionErrorV3 as WitActionError, ActionOutcomeV3 as WitActionOutcome,
    ActionPlanV3 as WitActionPlan, ActionRequestV3 as WitActionRequest,
};

/// Runs one `sync` export call: a fresh `P` per call, as each call gets a
/// fresh instance anyway.
#[doc(hidden)]
pub fn sync<P: Plugin + Default>(req: WitSyncRequest) -> Result<WitSyncPage, WitPluginError> {
    let settings: Value = serde_json::from_str(&req.settings).map_err(|e| {
        WitPluginError::Other(format!("the host sent settings that are not JSON: {e}"))
    })?;
    let req = SyncRequest::new(req.resource, req.cursor, settings);
    P::default()
        .sync(&WasmHost, req)
        .map(page_to_wit)
        .map_err(error_to_wit)
}

/// Runs one `plan-action` export call, with a fresh `P` as for `sync`.
#[doc(hidden)]
pub fn plan_action<P: Plugin + Default>(
    req: WitActionRequest,
) -> Result<WitActionPlan, WitActionError> {
    let req = action_request_from_wit(req)?;
    P::default()
        .plan_action(&WasmHost, req)
        .map(plan_to_wit)
        .map_err(action_error_to_wit)
}

/// Runs one `complete-action` export call, with a fresh `P` as for `sync`.
#[doc(hidden)]
pub fn complete_action<P: Plugin + Default>(
    req: WitActionRequest,
    plan: WitActionPlan,
    responses: Vec<WitHttpResponse>,
) -> Result<WitActionOutcome, WitActionError> {
    let req = action_request_from_wit(req)?;
    let plan = ActionPlan::new(
        plan.summary,
        plan.requests.into_iter().map(request_from_wit).collect(),
    )
    .with_details(plan.details)
    .with_source_version(plan.source_version);
    let responses = responses.into_iter().map(response_from_wit).collect();
    P::default()
        .complete_action(&WasmHost, req, plan, responses)
        .map(|outcome: ActionOutcome| WitActionOutcome {
            message: outcome.message,
            url: outcome.url,
            sync: outcome.sync,
        })
        .map_err(action_error_to_wit)
}

/// The host as a guest sees it: the `host` imports.
struct WasmHost;

impl HostApi for WasmHost {
    fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        host::http_request(&request_to_wit(req))
            .map(response_from_wit)
            .map_err(http_error_from_wit)
    }

    fn http_batch(&self, reqs: Vec<HttpRequest>) -> Vec<Result<HttpResponse, HttpError>> {
        let wit_reqs: Vec<wit_v3::HttpRequestV3> = reqs.into_iter().map(request_to_wit).collect();
        host::http_batch(&wit_reqs)
            .into_iter()
            .map(|r| r.map(response_from_wit).map_err(http_error_from_wit))
            .collect()
    }

    fn log(&self, level: LogLevel, message: &str) {
        let level = match level {
            LogLevel::Debug => wit::LogLevel::Debug,
            LogLevel::Info => wit::LogLevel::Info,
            LogLevel::Warn => wit::LogLevel::Warn,
            LogLevel::Error => wit::LogLevel::Error,
        };
        host::log(level, message);
    }
}

fn request_to_wit(req: HttpRequest) -> wit_v3::HttpRequestV3 {
    wit_v3::HttpRequestV3 {
        method: match req.method {
            HttpMethod::Get => wit::HttpMethod::Get,
            HttpMethod::Head => wit::HttpMethod::Head,
            HttpMethod::Post => wit::HttpMethod::Post,
            HttpMethod::Put => wit::HttpMethod::Put,
            HttpMethod::Patch => wit::HttpMethod::Patch,
            HttpMethod::Delete => wit::HttpMethod::Delete,
        },
        url: req.url,
        headers: req.headers,
        body: req.body,
        auth: req.auth.map(|auth| match auth {
            Auth::Bearer { secret } => wit_v3::AuthV3::Bearer(secret),
            Auth::Basic {
                user_secret,
                password_secret,
            } => wit_v3::AuthV3::Basic((user_secret, password_secret)),
            Auth::Header { name, secret } => wit_v3::AuthV3::Header((name, secret)),
            Auth::Headers { headers } => wit_v3::AuthV3::Headers(
                headers
                    .into_iter()
                    .map(|h| wit_v3::HeaderAuth {
                        name: h.name,
                        secret: h.secret,
                    })
                    .collect(),
            ),
            Auth::AwsSigV4 {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
                region,
                service,
            } => wit_v3::AuthV3::AwsSigv4(wit_v3::AwsSigv4Auth {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
                region,
                service,
            }),
        }),
    }
}

fn request_from_wit(req: wit_v3::HttpRequestV3) -> HttpRequest {
    let method = match req.method {
        wit::HttpMethod::Get => HttpMethod::Get,
        wit::HttpMethod::Head => HttpMethod::Head,
        wit::HttpMethod::Post => HttpMethod::Post,
        wit::HttpMethod::Put => HttpMethod::Put,
        wit::HttpMethod::Patch => HttpMethod::Patch,
        wit::HttpMethod::Delete => HttpMethod::Delete,
    };
    let auth = req.auth.map(|auth| match auth {
        wit_v3::AuthV3::Bearer(secret) => Auth::Bearer { secret },
        wit_v3::AuthV3::Basic((user_secret, password_secret)) => Auth::Basic {
            user_secret,
            password_secret,
        },
        wit_v3::AuthV3::Header((name, secret)) => Auth::Header { name, secret },
        wit_v3::AuthV3::Headers(headers) => Auth::Headers {
            headers: headers
                .into_iter()
                .map(|h| HeaderAuth::new(h.name, h.secret))
                .collect(),
        },
        wit_v3::AuthV3::AwsSigv4(s) => Auth::AwsSigV4 {
            access_key_secret: s.access_key_secret,
            secret_key_secret: s.secret_key_secret,
            session_token_secret: s.session_token_secret,
            region: s.region,
            service: s.service,
        },
    });
    HttpRequest::new(method, req.url)
        .with_headers(req.headers)
        .with_body(req.body)
        .with_auth(auth)
}

fn response_from_wit(resp: wit::HttpResponse) -> HttpResponse {
    HttpResponse::new(resp.status, resp.headers, resp.body)
}

fn http_error_from_wit(err: wit::HttpError) -> HttpError {
    match err {
        wit::HttpError::Denied(reason) => HttpError::Denied { reason },
        wit::HttpError::SecretMissing(key) => HttpError::SecretMissing { key },
        wit::HttpError::Timeout => HttpError::Timeout,
        wit::HttpError::TooLarge => HttpError::TooLarge,
        wit::HttpError::Transport(message) => HttpError::Transport { message },
    }
}

fn page_to_wit(page: SyncPage) -> WitSyncPage {
    WitSyncPage {
        upserts: page.upserts.into_iter().map(item_to_wit).collect(),
        deletes: page.deletes,
        next_cursor: page.next_cursor,
        done: page.done,
        snapshot_complete: page.snapshot_complete,
    }
}

fn item_to_wit(item: Item) -> wit::Item {
    wit::Item {
        id: item.id,
        title: item.title,
        url: item.url,
        updated_at: item
            .updated_at
            .map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true)),
        version: item.version,
        fields: item.fields.to_string(),
    }
}

fn error_to_wit(err: PluginError) -> WitPluginError {
    match err {
        PluginError::Auth { message } => WitPluginError::Auth(message),
        PluginError::RateLimited {
            retry_after_secs,
            message,
        } => WitPluginError::RateLimited((retry_after_secs, message)),
        PluginError::Settings { message } => WitPluginError::Settings(message),
        PluginError::Http { message } => WitPluginError::Http(message),
        PluginError::Other { message } => WitPluginError::Other(message),
        // A sync is never refused or in conflict: the contract-1 error has
        // no such case, and the daemon retries it like `other`.
        PluginError::Refused { message } | PluginError::Conflict { message } => {
            WitPluginError::Other(message)
        }
    }
}

/// The host's `action-request` as the contract's: its JSON and its target's
/// time read back.
fn action_request_from_wit(req: WitActionRequest) -> Result<ActionRequest, WitActionError> {
    let json = |what: &str, text: &str| {
        serde_json::from_str::<Value>(text).map_err(|e| {
            WitActionError::Other(format!("the host sent {what} that are not JSON: {e}"))
        })
    };
    let target = match req.target {
        None => None,
        Some(item) => {
            let updated_at = item
                .updated_at
                .map(|t| {
                    DateTime::parse_from_rfc3339(&t)
                        .map(|t| t.with_timezone(&Utc))
                        .map_err(|e| {
                            WitActionError::Other(format!(
                                "the host sent a time that is not RFC 3339: {e}"
                            ))
                        })
                })
                .transpose()?;
            Some(
                Item::new(item.id, item.title)
                    .with_url(item.url)
                    .with_updated_at(updated_at)
                    .with_version(item.version)
                    .with_fields(json("fields", &item.fields)?),
            )
        }
    };
    Ok(ActionRequest::new(
        req.action,
        json("inputs", &req.inputs)?,
        json("settings", &req.settings)?,
    )
    .with_resource(req.resource)
    .with_target(target))
}

fn plan_to_wit(plan: ActionPlan) -> WitActionPlan {
    WitActionPlan {
        summary: plan.summary,
        details: plan.details,
        requests: plan.requests.into_iter().map(request_to_wit).collect(),
        source_version: plan.source_version,
    }
}

fn action_error_to_wit(err: PluginError) -> WitActionError {
    match err {
        PluginError::Auth { message } => WitActionError::Auth(message),
        PluginError::RateLimited {
            retry_after_secs,
            message,
        } => WitActionError::RateLimited((retry_after_secs, message)),
        PluginError::Settings { message } => WitActionError::Settings(message),
        PluginError::Http { message } => WitActionError::Http(message),
        PluginError::Other { message } => WitActionError::Other(message),
        PluginError::Refused { message } => WitActionError::Refused(message),
        PluginError::Conflict { message } => WitActionError::Conflict(message),
    }
}

/// Exports `$plugin` (a type implementing [`Plugin`](crate::Plugin) and
/// `Default`) as the `sync`, `plan-action` and `complete-action` functions
/// of a WebAssembly component of the world `plugin-v3`, built for
/// `wasm32-wasip2`. Such a component imports `host-v3`, so it loads only on a
/// daemon that links `host-v3`. Use it once, in a `cdylib` crate that enables
/// this crate's `wasm-guest` feature.
#[macro_export]
macro_rules! export_wasm_plugin {
    ($plugin:ty) => {
        const _: () = {
            struct SmithagentsWasmPlugin;

            impl $crate::wasm_guest::Guest for SmithagentsWasmPlugin {
                fn sync(
                    req: $crate::wasm_guest::WitSyncRequest,
                ) -> ::core::result::Result<
                    $crate::wasm_guest::WitSyncPage,
                    $crate::wasm_guest::WitPluginError,
                > {
                    $crate::wasm_guest::sync::<$plugin>(req)
                }

                fn plan_action(
                    req: $crate::wasm_guest::WitActionRequest,
                ) -> ::core::result::Result<
                    $crate::wasm_guest::WitActionPlan,
                    $crate::wasm_guest::WitActionError,
                > {
                    $crate::wasm_guest::plan_action::<$plugin>(req)
                }

                fn complete_action(
                    req: $crate::wasm_guest::WitActionRequest,
                    plan: $crate::wasm_guest::WitActionPlan,
                    responses: ::std::vec::Vec<$crate::wasm_guest::WitHttpResponse>,
                ) -> ::core::result::Result<
                    $crate::wasm_guest::WitActionOutcome,
                    $crate::wasm_guest::WitActionError,
                > {
                    $crate::wasm_guest::complete_action::<$plugin>(req, plan, responses)
                }
            }

            $crate::wasm_guest::bindings::export!(
                SmithagentsWasmPlugin with_types_in $crate::wasm_guest::bindings
            );
        };
    };
}
