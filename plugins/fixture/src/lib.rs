//! The fixture plugin: one resource per behaviour the host must handle, so the
//! same conformance suite can run against every runtime.
//!
//! `spin`, `bloat` and `forever` are for the WebAssembly tests only: a native
//! runtime cannot stop a thread that never returns.
//!
//! Its actions (contract 2), chosen by the action's id, are one per
//! behaviour a host or the daemon must handle in an action's two calls.

use serde_json::{json, Value};
use smithagents_plugin_sdk::{
    ActionOutcome, ActionPlan, ActionRequest, Auth, HeaderAuth, HostApi, HttpMethod, HttpRequest,
    HttpResponse, Item, LogLevel, Plugin, PluginError, SyncPage, SyncRequest,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct Fixture;

fn item(id: String) -> Item {
    let title = format!("Item {id}");
    Item::new(id, title)
}

fn page(upserts: Vec<Item>, next_cursor: Option<String>, done: bool) -> SyncPage {
    SyncPage::new(upserts)
        .with_next_cursor(next_cursor)
        .with_done(done)
        .with_snapshot_complete(done)
}

fn empty_done() -> SyncPage {
    page(Vec::new(), None, true)
}

/// Three pages of two items; the cursors are "1" and "2", and the last page
/// carries "3". From "3" nothing is listed: an empty done page that keeps
/// "3" and claims no snapshot (a complete empty snapshot would tell the host
/// that every item is gone).
fn items(cursor: Option<&str>) -> SyncPage {
    let (first, next, done) = match cursor {
        None => (1, "1", false),
        Some("1") => (3, "2", false),
        Some("2") => (5, "3", true),
        Some("3") => {
            return SyncPage::new(Vec::new())
                .with_next_cursor(Some("3".into()))
                .with_done(true)
        }
        Some(_) => return empty_done(),
    };
    let upserts = (first..first + 2)
        .map(|n| item(format!("item-{n}")))
        .collect();
    page(upserts, Some(next.into()), done)
}

fn setting_url(settings: &Value) -> Result<String, PluginError> {
    settings
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| PluginError::Settings {
            message: "settings.url is required".into(),
        })
}

/// A number, or a string holding one: packed manifests declare settings as text.
fn setting_ms(settings: &Value) -> Result<u64, PluginError> {
    let ms = match settings.get("ms") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    };
    ms.ok_or_else(|| PluginError::Settings {
        message: "settings.ms must be a number of milliseconds".into(),
    })
}

fn fetch(
    host: &dyn HostApi,
    method: HttpMethod,
    settings: &Value,
) -> Result<SyncPage, PluginError> {
    let resp = host
        .http(
            HttpRequest::new(method, setting_url(settings)?).with_auth(Some(Auth::Bearer {
                secret: "token".into(),
            })),
        )
        .map_err(|e| PluginError::Http {
            message: e.to_string(),
        })?;
    let mut it = item("http-1".into());
    it.fields = json!({
        "status": resp.status,
        "body": String::from_utf8_lossy(&resp.body),
    });
    Ok(page(vec![it], None, true))
}

impl Plugin for Fixture {
    fn supports_actions(&self) -> bool {
        true
    }

    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        match req.resource.as_str() {
            "items" => Ok(items(req.cursor.as_deref())),
            "http" => fetch(host, HttpMethod::Get, &req.settings),
            "post" => fetch(host, HttpMethod::Post, &req.settings),
            "auth" => Err(PluginError::Auth {
                message: "the token was rejected".into(),
            }),
            "rate" => Err(PluginError::RateLimited {
                retry_after_secs: 120,
                message: "slow down".into(),
            }),
            "panic" => panic!("fixture panic"),
            "sleep" => {
                let ms = setting_ms(&req.settings)?;
                std::thread::sleep(std::time::Duration::from_millis(ms));
                Ok(empty_done())
            }
            "huge" => Ok(page(
                (0..501).map(|n| item(format!("huge-{n}"))).collect(),
                None,
                true,
            )),
            "dupe" => Ok(page(
                vec![item("same".into()), item("same".into())],
                None,
                true,
            )),
            "forever" => Ok(page(Vec::new(), Some("again".into()), false)),
            "spin" => loop {
                std::hint::spin_loop();
            },
            "bloat" => {
                let mut held: Vec<Vec<u8>> = Vec::new();
                loop {
                    let mut block: Vec<u8> = Vec::new();
                    if block.try_reserve_exact(1024 * 1024).is_err() {
                        return Err(PluginError::Other {
                            message: "allocation failed".into(),
                        });
                    }
                    block.resize(1024 * 1024, 1);
                    held.push(block);
                }
            }
            "hostcall-bomb" => {
                let msg = "x".repeat(9 * 1024 * 1024);
                host.log(LogLevel::Info, &msg);
                Ok(empty_done())
            }
            "batch" => {
                let url = setting_url(&req.settings)?;
                let reqs = (0..3)
                    .map(|i| {
                        HttpRequest::get(format!("{url}/{i}")).with_auth(Some(Auth::Headers {
                            headers: vec![HeaderAuth::new("X-Fixture-Auth", "token")],
                        }))
                    })
                    .collect();
                let statuses: Vec<u16> = host
                    .http_batch(reqs)
                    .into_iter()
                    .map(|res| {
                        res.map(|r| r.status).map_err(|e| PluginError::Http {
                            message: e.to_string(),
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut it = item("batch-1".into());
                it.fields = json!({ "statuses": statuses });
                Ok(page(vec![it], None, true))
            }
            "sigv4" => {
                let url = setting_url(&req.settings)?;
                let resp = host
                    .http(HttpRequest::get(url).with_auth(Some(Auth::AwsSigV4 {
                        access_key_secret: "token".into(),
                        secret_key_secret: "token".into(),
                        session_token_secret: None,
                        region: "us-east-1".into(),
                        service: "sts".into(),
                    })))
                    .map_err(|e| PluginError::Http {
                        message: e.to_string(),
                    })?;
                let mut it = item("sigv4-1".into());
                it.fields = json!({ "status": resp.status });
                Ok(page(vec![it], None, true))
            }
            other => Err(PluginError::Other {
                message: format!("unknown resource {other:?}"),
            }),
        }
    }

    fn plan_action(
        &self,
        host: &dyn HostApi,
        req: ActionRequest,
    ) -> Result<ActionPlan, PluginError> {
        if req.settings.get("refuse").and_then(Value::as_str) == Some("yes") {
            return Err(refused());
        }
        let url = || setting_url(&req.settings);
        match req.action.as_str() {
            "note" | "conflict" => note_plan(&req, vec![url()?], None),
            "checked-note" => {
                let seen = host
                    .http(request(HttpMethod::Get, url()?, Vec::new(), None))
                    .map_err(|e| PluginError::Http {
                        message: e.to_string(),
                    })?;
                let version = String::from_utf8_lossy(&seen.body)
                    .chars()
                    .take(64)
                    .collect();
                note_plan(&req, vec![url()?], Some(version))
            }
            "two-notes" => note_plan(&req, vec![url()?, format!("{}/second", url()?)], None),
            "slow-note" => {
                let ms = setting_ms(&req.settings)?;
                std::thread::sleep(std::time::Duration::from_millis(ms));
                note_plan(&req, vec![url()?], None)
            }
            "loud" => {
                let mut body = "a\u{200b}b".as_bytes().to_vec();
                body.extend_from_slice(&[b'x'; 9 * 1024]);
                Ok(ActionPlan::new(
                    "Add\u{202e} a note\nnow",
                    vec![request(
                        HttpMethod::Post,
                        url()?,
                        vec![("X-Fixture".into(), "a\tb".into())],
                        Some(body),
                    )],
                )
                .with_details(vec!["zero\u{200b}width".into()]))
            }
            "refuse" => Err(refused()),
            // A plan only `ActionPlan::validate` refuses: its counts are
            // in bounds, its summary is blank.
            "blank-summary" => Ok(ActionPlan::new(
                " \u{200b} ",
                vec![request(HttpMethod::Get, url()?, Vec::new(), None)],
            )),
            "write-in-plan" => {
                let answer = host.http(request(HttpMethod::Post, url()?, Vec::new(), None));
                Err(PluginError::Other {
                    message: match answer {
                        Err(e) => e.to_string(),
                        Ok(resp) => {
                            format!("the host sent a write while planning ({})", resp.status)
                        }
                    },
                })
            }
            "too-many" => Ok(ActionPlan::new(
                "Read eleven times",
                (0..11)
                    .map(|_| Ok(request(HttpMethod::Get, url()?, Vec::new(), None)))
                    .collect::<Result<_, PluginError>>()?,
            )),
            "panic" => panic!("fixture panic in a plan"),
            other => Err(PluginError::Other {
                message: format!("unknown action {other:?}"),
            }),
        }
    }

    fn complete_action(
        &self,
        _host: &dyn HostApi,
        req: ActionRequest,
        _plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, PluginError> {
        match req.action.as_str() {
            "note" | "checked-note" | "two-notes" | "slow-note" => {
                let last = responses
                    .last()
                    .map_or_else(|| "none".to_string(), |r| r.status.to_string());
                Ok(ActionOutcome::new(format!("noted ({last})")).with_sync(vec!["items".into()]))
            }
            "loud" => {
                let unit = "x\u{1b}[31m";
                let message = unit.repeat(LOUD_MESSAGE_BYTES.div_ceil(unit.len()));
                Ok(ActionOutcome::new(&message[..LOUD_MESSAGE_BYTES]))
            }
            "conflict" => Err(PluginError::Conflict {
                message: "the fixture saw a conflict".into(),
            }),
            other => Err(PluginError::Other {
                message: format!("the fixture completes no action {other:?}"),
            }),
        }
    }
}

/// The bytes of the `loud` action's outcome message.
const LOUD_MESSAGE_BYTES: usize = 10 * 1024;

fn refused() -> PluginError {
    PluginError::Refused {
        message: "the fixture refuses".into(),
    }
}

/// A request that names the secret `token`, as every one of the fixture's
/// does.
fn request(
    method: HttpMethod,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
) -> HttpRequest {
    HttpRequest::new(method, url)
        .with_headers(headers)
        .with_body(body)
        .with_auth(Some(Auth::Bearer {
            secret: "token".into(),
        }))
}

/// A `POST` of the `text` input to each of `urls`, as `note` plans it.
fn note_plan(
    req: &ActionRequest,
    urls: Vec<String>,
    source_version: Option<String>,
) -> Result<ActionPlan, PluginError> {
    let text = req
        .inputs
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let summary = match &req.target {
        Some(target) => format!("Add a note to {}", target.title),
        None => "Add a note".to_string(),
    };
    let headers = vec![
        ("Content-Type".to_string(), "text/plain".to_string()),
        ("X-Fixture".to_string(), "note".to_string()),
    ];
    Ok(ActionPlan::new(
        summary,
        urls.into_iter()
            .map(|url| {
                request(
                    HttpMethod::Post,
                    url,
                    headers.clone(),
                    Some(text.as_bytes().to_vec()),
                )
            })
            .collect(),
    )
    .with_details(vec![format!("{} bytes", text.len())])
    .with_source_version(source_version))
}
