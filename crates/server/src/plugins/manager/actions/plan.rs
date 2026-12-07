//! Checking a start, planning one target, and the plan as a person is
//! shown it, with the digest of what is shown and what would be sent.

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use serde_json::Value;
use sha2::{Digest, Sha256};
use smithagents_core::action::{
    Credential, PlannedRequest, RequestBody, RunPlan, StartRunsRequest,
    MAX_CREDENTIAL_HEADER_BYTES, MAX_LINE_CHARS, MAX_SHOWN_BODY_BYTES, MAX_TARGET_ID_BYTES,
};
use smithagents_core::plugin::ResourceItem;
use smithagents_plugin_host::{CallError, CallPurpose, HostServices, PlannedTarget};
use smithagents_plugin_protocol::text::{hidden, keep_lines, line};
use smithagents_plugin_protocol::{
    ActionDecl, ActionPlan, ActionRequest, Auth, HttpError, HttpMethod, HttpRequest, Item,
    PluginError, Scope, MAX_SELECTION,
};

use super::super::{clean_message, Inner, Managed, ManagerError, PluginBackend};
use super::{command, NothingDone};
use crate::plugins::settings;
use crate::store::PlanToSend;

const ONE_RECORD: &str = "this action applies to one record";
const SELECTION: &str = "this action applies to 1 to 50 records";
const NO_RECORD: &str = "this action applies to no record";
const NOT_THAT_RESOURCE: &str = "the action does not apply to that resource";
const NAME_THE_RESOURCE: &str = "name the resource the records belong to";
const NO_RESOURCE: &str = "this action applies to no resource";
const NAMED_TWICE: &str = "a record is named twice";
const BAD_ID: &str = "a record id is empty or longer than 4 KiB";

/// What planning one target gave.
pub(super) enum Planned {
    /// A plan to propose: as it will be sent, as it is shown, and the digest
    /// of the two ([`planned`] makes one, and nothing else should).
    Plan {
        send: PlanToSend,
        shown: RunPlan,
        digest: String,
    },
    /// The plugin refused it: its message, cleaned.
    Refused(String),
    /// Why it could not be planned, cleaned.
    Failed(String),
}

/// A start that passed every check: what each of its runs is planned with.
pub(super) struct Start {
    /// The resource its records belong to; none for an action that applies
    /// to none.
    pub(super) resource: Option<String>,
    /// One per run, in the order named: each stored record, or `None` for
    /// the one run of an action on a resource or of the plugin's own.
    pub(super) targets: Vec<Option<ResourceItem>>,
    /// The inputs as checked: the declared keys, each value as given.
    pub(super) inputs: Value,
    /// The plugin's settings with the manifest's defaults filled in.
    pub(super) settings: Value,
}

/// Checks a start of `decl`, in this order, before anything is planned or
/// stored: the plugin usable as for a sync (`Disabled`) and its settings
/// valid (`InvalidSettings`); the targets and the resource for the action's
/// scope (`InvalidTargets`); the inputs, and each record an `options_from`
/// input names (`InvalidInputs`); each target a stored record
/// (`UnknownRecord`).
pub(super) async fn check_start(
    inner: &Inner,
    plugin: &Managed,
    decl: &ActionDecl,
    req: &StartRunsRequest,
) -> Result<Start, ManagerError> {
    let stored = {
        let live = plugin.live();
        if !plugin.can_run() || !live.enabled || inner.stopping.load(Ordering::SeqCst) {
            return Err(ManagerError::Disabled);
        }
        if let Some(message) = live.settings_problem() {
            return Err(ManagerError::InvalidSettings(message.to_string()));
        }
        live.settings.clone()
    };
    let settings =
        settings::effective(&plugin.manifest, &stored).map_err(ManagerError::InvalidSettings)?;
    let resource = check_targets(decl, req)?;
    let inputs = decl
        .check_inputs(&req.inputs)
        .map_err(|e| ManagerError::InvalidInputs(e.to_string()))?;
    for input in &decl.inputs {
        let (Some(from), Some(id)) = (
            &input.options_from,
            inputs.get(&input.key).and_then(Value::as_str),
        ) else {
            continue;
        };
        if inner
            .store
            .get_item(&plugin.id, &from.resource, id)
            .await?
            .is_none()
        {
            return Err(ManagerError::InvalidInputs(format!(
                "input \"{}\" names no stored record of its resource",
                input.key
            )));
        }
    }
    let mut targets = Vec::with_capacity(req.targets.len().max(1));
    if let Some(resource) = &resource {
        for id in &req.targets {
            let item = inner
                .store
                .get_item(&plugin.id, resource, id)
                .await?
                .ok_or(ManagerError::UnknownRecord)?;
            targets.push(Some(item));
        }
    }
    if targets.is_empty() {
        targets.push(None);
    }
    Ok(Start {
        resource,
        targets,
        inputs,
        settings,
    })
}

/// The resource `req`'s records belong to, after checking them and it
/// against `decl`: how many records its scope takes (a `row` one, a
/// `selection` 1 to 50, a `resource` and an action without `applies_to`
/// none); the resource, one `applies_to` names, which may be left out when
/// it names one, and none for an action without `applies_to`; no record
/// named twice; and each id 1 to 4096 bytes.
fn check_targets(
    decl: &ActionDecl,
    req: &StartRunsRequest,
) -> Result<Option<String>, ManagerError> {
    let refused = |sentence: &'static str| Err(ManagerError::InvalidTargets(sentence));
    let count = req.targets.len();
    let Some(to) = &decl.applies_to else {
        if count > 0 {
            return refused(NO_RECORD);
        }
        if req.resource.is_some() {
            return refused(NO_RESOURCE);
        }
        return Ok(None);
    };
    match to.scope {
        Scope::Row if count != 1 => return refused(ONE_RECORD),
        Scope::Selection if !(1..=MAX_SELECTION).contains(&count) => return refused(SELECTION),
        Scope::Resource if count > 0 => return refused(NO_RECORD),
        Scope::Row | Scope::Selection | Scope::Resource => {}
        // A scope this build does not know: it cannot be started.
        _ => return Err(ManagerError::UnknownAction),
    }
    let resource = match (&req.resource, to.resources.as_slice()) {
        (Some(kind), kinds) if kinds.contains(kind) => kind.clone(),
        (Some(_), _) => return refused(NOT_THAT_RESOURCE),
        (None, [one]) => one.clone(),
        (None, _) => return refused(NAME_THE_RESOURCE),
    };
    let mut seen = HashSet::new();
    if !req.targets.iter().all(|id| seen.insert(id.as_str())) {
        return refused(NAMED_TWICE);
    }
    if req
        .targets
        .iter()
        .any(|id| id.is_empty() || id.len() > MAX_TARGET_ID_BYTES)
    {
        return refused(BAD_ID);
    }
    Ok(Some(resource))
}

/// Plans one run of `decl` on `target` (none for an action that applies to
/// no record) with the checked `inputs` and the effective `settings`. The
/// plugin's plan is validated, and each of its requests checked as the
/// daemon's send would check it, before it is shown: a request the send
/// would refuse fails the run. `Refused` from the plugin refuses the run;
/// any other error fails it ([`failed_call`]).
///
/// An action bound to a command is not the plugin code's to plan: its plan
/// is the command line the binding makes ([`command::plan`]), and the
/// plugin is not called.
pub(super) async fn plan_target(
    inner: &Inner,
    plugin: &Managed,
    decl: &ActionDecl,
    resource: Option<&str>,
    target: Option<&ResourceItem>,
    inputs: &Value,
    settings: &Value,
) -> Planned {
    if let Some(binding) = &decl.command {
        return command::plan(&inner.actions.home, binding, target, inputs);
    }
    let loaded = match &plugin.loaded {
        Ok(loaded) => loaded,
        Err(message) => return Planned::Failed(clean_message(message)),
    };
    let rt = match &loaded.backend {
        PluginBackend::Code(rt) => rt,
        PluginBackend::Command | PluginBackend::ManifestOnly => {
            return Planned::Failed("this plugin has no code for actions".into());
        }
    };
    let req = ActionRequest::new(decl.id.clone(), inputs.clone(), settings.clone())
        .with_resource(resource.map(str::to_owned))
        .with_target(target.map(item_of));
    let call = loaded.services.begin_call(CallPurpose::Plan);
    let e = match rt.plan_action(call, req).await {
        Ok(plan) => return proposal(&loaded.services, plan),
        Err(e) => e,
    };
    if let CallError::Plugin(PluginError::Refused { message }) = &e {
        return Planned::Refused(clean_message(message));
    }
    Planned::Failed(failed_call(inner, plugin, &e))
}

/// What a call into `plugin` for an action that failed with `e` does: `Auth`
/// makes the daemon forget the plugin's cached secrets. Returns the error as a
/// run shows it, through [`clean_message`].
pub(super) fn failed_call(inner: &Inner, plugin: &Managed, e: &CallError) -> String {
    if matches!(e, CallError::Plugin(PluginError::Auth { .. })) {
        // The service refused the credentials: what was cached is not
        // asked for again.
        inner.secrets.forget(plugin.manifest.id());
    }
    clean_message(&e.to_string())
}

/// `plan` made ready to propose: validated, each request checked by
/// `services` as the send would check it, its credential's header name
/// within [`MAX_CREDENTIAL_HEADER_BYTES`], and shown.
fn proposal(services: &HostServices, plan: ActionPlan) -> Planned {
    if let Err(e) = plan.validate() {
        return Planned::Failed(clean_message(&CallError::from(e).to_string()));
    }
    let m = plan.requests.len();
    let mut requests = Vec::with_capacity(m);
    for (n, request) in plan.requests.iter().enumerate() {
        match services
            .check_request(request)
            .and_then(|to| credential_within_bound(request).map(|()| to))
        {
            Ok(to) => requests.push(shown_request(request, to)),
            Err(e) => return Planned::Failed(could_not_be_sent(n + 1, m, &e)),
        }
    }
    // A summary or a detail is shown as one line, which turns a hidden
    // character into a space: the plan cannot be shown as the plugin wrote
    // it, so each request says so, and the app offers no Approve.
    if words_hide_something(&plan) {
        for request in &mut requests {
            request.hidden_characters = true;
        }
    }
    let shown = RunPlan::Requests {
        summary: line(&plan.summary, MAX_LINE_CHARS),
        details: plan
            .details
            .iter()
            .map(|detail| line(detail, MAX_LINE_CHARS))
            .collect(),
        requests,
    };
    planned(shown, PlanToSend::Requests { plan })
}

/// Request `n` of `m` is refused before anything left, with the host's
/// `reason`: at a plan, as the send would refuse it, or at the send itself.
pub(super) fn could_not_be_sent(n: usize, m: usize, reason: &HttpError) -> String {
    clean_message(&format!("request {n} of {m} could not be sent: {reason}"))
}

/// A plan to propose: `shown` and `send` with their [`digest`], computed
/// here, once, from exactly the two; or, should either not be written as
/// JSON, a run that fails with a fixed sentence (ended by `send`'s kind),
/// so that no two plans ever share a digest for being unwritable.
pub(super) fn planned(shown: RunPlan, send: PlanToSend) -> Planned {
    match digest(&shown, &send) {
        Some(digest) => Planned::Plan {
            send,
            shown,
            digest,
        },
        None => Planned::Failed(NothingDone::Unrecordable.sentence(Some(&send))),
    }
}

/// SHA-256 over the shown plan's JSON followed by the send plan's JSON, in
/// lower-case hex: two plans that differ in anything shown, or in anything
/// sent (a header, the credential named, any byte of a body), differ in it.
/// `None` when either cannot be written as JSON, which these types never
/// give (every map in them is keyed by text), and never a digest of less.
pub(super) fn digest(shown: &RunPlan, send: &PlanToSend) -> Option<String> {
    let mut sha = Sha256::new();
    sha.update(serde_json::to_vec(shown).ok()?);
    sha.update(serde_json::to_vec(send).ok()?);
    Some(format!("{:x}", sha.finalize()))
}

/// A request's credential names a header of at most
/// [`MAX_CREDENTIAL_HEADER_BYTES`]: the plan names it, and the host's own
/// parser takes one of up to 64 KiB. Refused as the host refuses a request.
fn credential_within_bound(request: &HttpRequest) -> Result<(), HttpError> {
    match &request.auth {
        Some(Auth::Header { name, .. }) if name.len() > MAX_CREDENTIAL_HEADER_BYTES => {
            Err(HttpError::Denied {
                reason: format!(
                    "the auth header's name is longer than {MAX_CREDENTIAL_HEADER_BYTES} bytes"
                ),
            })
        }
        Some(Auth::Bearer { .. } | Auth::Basic { .. } | Auth::Header { .. }) | None | Some(_) => {
            Ok(())
        }
    }
}

/// A stored record as the contract's [`Item`], exactly as the store holds
/// it.
pub(super) fn item_of(stored: &ResourceItem) -> Item {
    Item::new(stored.id.clone(), stored.title.clone())
        .with_url(stored.url.clone())
        .with_updated_at(stored.updated_at)
        .with_version(stored.version.clone())
        .with_fields(stored.fields.clone())
}

/// `request` as a person approving it is shown it: its method, where it
/// goes (`to`, from [`HostServices::check_request`]), each header's value
/// as one line, the credential it names by its secrets' keys, and its body
/// ([`shown_body`]). `hidden_characters` says showing changed a header's
/// value (whatever is shown of it differs from what is sent: a hidden
/// character, white space collapsed or trimmed, or a cut) or that the body
/// holds a hidden character or bytes that are not UTF-8, anywhere
/// ([`shown_body`]); [`proposal`] also sets it when the summary or a detail
/// holds a hidden character.
fn shown_request(request: &HttpRequest, to: PlannedTarget) -> PlannedRequest {
    let mut hidden_characters = false;
    let headers = request
        .headers
        .iter()
        .map(|(name, value)| {
            let shown = line(value, MAX_LINE_CHARS);
            hidden_characters |= shown != *value;
            (name.clone(), shown)
        })
        .collect();
    // An empty body is no body: the send sends none.
    let body = request
        .body
        .as_deref()
        .filter(|body| !body.is_empty())
        .map(|body| {
            let (shown, changed) = shown_body(body);
            hidden_characters |= changed;
            shown
        });
    PlannedRequest {
        method: method_name(request.method).to_owned(),
        host: to.host,
        path: to.path,
        headers,
        credential: request.auth.as_ref().map(credential),
        body,
        hidden_characters,
    }
}

/// A body as it is shown: its first 8 KiB, cut before a character it holds
/// rather than through one, read lossily, its line breaks kept and every
/// other hidden character a space ([`keep_lines`]); and its whole size.
/// The bool says the body may hide something, anywhere in it and not only
/// in what is shown: bytes that are not UTF-8, or a hidden character other
/// than a line feed, a tab or a `\r\n` ([`shown_as_sent`]). A body of
/// several lines is ordinary and is not flagged, though its `\r\n` is shown
/// as a line break and its tab as a space; a cut alone does not count.
fn shown_body(body: &[u8]) -> (RequestBody, bool) {
    let read = String::from_utf8_lossy(head(body, MAX_SHOWN_BODY_BYTES));
    let text = keep_lines(&read);
    let size = u64::try_from(body.len()).unwrap_or(u64::MAX);
    (RequestBody { text, size }, !shown_as_sent(body))
}

/// Whether `body` hides nothing, anywhere in it (past the first 8 KiB as
/// well as in them): UTF-8 throughout, and no character [`hidden`] names
/// but a line feed, a tab, or a carriage return just before a line feed.
/// A cut is not looked at.
fn shown_as_sent(body: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let ordinary = match c {
            '\n' | '\t' => true,
            '\r' => chars.next_if_eq(&'\n').is_some(),
            c => !hidden(c),
        };
        if !ordinary {
            return false;
        }
    }
    true
}

/// Whether the plan's summary or a detail holds a character [`hidden`]
/// names (a line break included), which its one line ([`line`]) would show
/// as a space.
fn words_hide_something(plan: &ActionPlan) -> bool {
    std::iter::once(&plan.summary)
        .chain(&plan.details)
        .any(|text| text.chars().any(hidden))
}

/// The first `max` bytes of `body`, or fewer so as not to cut a character
/// in two: when the byte at `max` continues a character that begins at
/// most three bytes before it, the head ends where that character begins.
fn head(body: &[u8], max: usize) -> &[u8] {
    if body.len() <= max {
        return body;
    }
    let continues = |byte: u8| byte & 0xc0 == 0x80;
    if continues(body[max]) {
        for back in 1..=3.min(max) {
            let first = body[max - back];
            if continues(first) {
                continue;
            }
            let len = match first {
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf7 => 4,
                _ => 1,
            };
            if len > back {
                return &body[..max - back];
            }
            break;
        }
    }
    &body[..max]
}

/// The header a request's `auth` fills and the keys of the secrets it
/// names, never a value.
fn credential(auth: &Auth) -> Credential {
    let (header, secrets) = match auth {
        Auth::Bearer { secret } => ("Authorization".to_owned(), vec![secret.clone()]),
        Auth::Basic {
            user_secret,
            password_secret,
        } => (
            "Authorization".to_owned(),
            vec![user_secret.clone(), password_secret.clone()],
        ),
        Auth::Header { name, secret } => (name.clone(), vec![secret.clone()]),
        Auth::Headers { headers } => (
            headers
                .iter()
                .map(|h| h.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            headers.iter().map(|h| h.secret.clone()).collect(),
        ),
        Auth::AwsSigV4 {
            access_key_secret,
            secret_key_secret,
            session_token_secret,
            ..
        } => {
            let mut secrets = vec![access_key_secret.clone(), secret_key_secret.clone()];
            if let Some(tok) = session_token_secret {
                secrets.push(tok.clone());
            }
            ("Authorization".to_owned(), secrets)
        }
        _ => (String::new(), Vec::new()),
    };
    Credential { header, secrets }
}

/// The method as HTTP writes it.
fn method_name(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Head => "HEAD",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
        _ => "UNKNOWN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use smithagents_plugin_github::GitHub;
    use smithagents_plugin_protocol::{HostApi, HttpResponse, LogLevel, Plugin};

    #[test]
    fn a_body_is_cut_before_a_character_not_through_it() {
        // "é" is two bytes, "€" three, "😀" four: each straddling the cut.
        for (c, len) in [("é", 2), ("€", 3), ("😀", 4)] {
            for inside in 1..len {
                let mut body = vec![b'x'; 8 - inside];
                body.extend_from_slice(c.as_bytes());
                body.push(b'y');
                assert_eq!(head(&body, 8), &body[..8 - inside], "{c} {inside}");
            }
            // Ending exactly at the cut: kept whole.
            let mut body = vec![b'x'; 8 - len];
            body.extend_from_slice(c.as_bytes());
            body.push(b'y');
            assert_eq!(head(&body, 8), &body[..8], "{c}");
        }
        // Bytes that are not UTF-8 are cut where they are.
        assert_eq!(head(&[0x80; 12], 8), &[0x80; 8]);
        assert_eq!(head(b"short", 8), b"short");
    }

    #[test]
    fn a_shown_body_says_when_showing_changed_it() {
        let (shown, changed) = shown_body(b"one\ntwo");
        assert_eq!(
            (shown.text.as_str(), shown.size, changed),
            ("one\ntwo", 7, false)
        );
        let (shown, changed) = shown_body("a\u{200b}b".as_bytes());
        assert_eq!((shown.text.as_str(), changed), ("a b", true));
        let (shown, changed) = shown_body(&[b'h', b'i', 0xff]);
        assert_eq!((shown.text.as_str(), changed), ("hi\u{fffd}", true));
        // Cut, and nothing else: not changed.
        let (shown, changed) = shown_body(&[b'x'; 9 * 1024]);
        assert_eq!(
            (shown.text.len(), shown.size, changed),
            (8 * 1024, 9 * 1024, false)
        );
    }

    #[test]
    fn a_hidden_character_anywhere_in_the_body_is_flagged() {
        // 9 KiB of `x`, then `tail`: what is shown is the first 8 KiB.
        let past = |tail: &[u8]| {
            let mut body = vec![b'x'; 9 * 1024];
            body.extend_from_slice(tail);
            body
        };
        // Plain past the cut, or ordinary lines there (a line feed, a blank
        // line, `\r\n`, a tab): cut, and not flagged.
        for tail in [&b"plain"[..], b"a\nb", b"\n\n", b"a\r\nb", b"a\tb"] {
            let (shown, changed) = shown_body(&past(tail));
            assert_eq!((shown.text.len(), changed), (8 * 1024, false), "{tail:?}");
        }
        // Past the first 8 KiB: a zero-width space, a bidirectional mark, a
        // lone carriage return, a line separator, a next-line control, and
        // bytes that are not UTF-8.
        for tail in [
            "a\u{200b}b".as_bytes(),
            "\u{202e}".as_bytes(),
            b"a\rb",
            b"a\r",
            "a\u{2028}b".as_bytes(),
            "a\u{85}b".as_bytes(),
            b"\xff\xfe",
        ] {
            let (shown, changed) = shown_body(&past(tail));
            assert!(changed, "{tail:?}");
            assert_eq!(
                shown.text,
                "x".repeat(8 * 1024),
                "{tail:?}: still the first 8 KiB"
            );
        }
    }

    /// GitHub as the plugin's own tests script it, answered by the kind of
    /// address: an issue is open, a branch is at one commit, and no pull
    /// request is open.
    struct GitHubAnswers;

    impl HostApi for GitHubAnswers {
        fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
            let body = if req.url.contains("/pulls?") {
                json!([])
            } else if req.url.contains("/branches/") {
                json!({ "commit": { "sha": "0123456789abcdef0123456789abcdef01234567" } })
            } else {
                json!({ "number": 7, "state": "open" })
            };
            Ok(HttpResponse::new(
                200,
                vec![("Content-Type".to_owned(), "application/json".to_owned())],
                body.to_string().into_bytes(),
            ))
        }

        fn log(&self, _level: LogLevel, _message: &str) {}
    }

    /// A body of several lines (a blank one, a `\r\n` and a tab among them)
    /// is not flagged, in the first 8 KiB as past them; and each action the
    /// GitHub plugin ships, planned as its own tests plan it, with a comment
    /// or a description of those lines, flags nothing: Approve is offered.
    #[test]
    fn an_ordinary_plan_of_several_lines_is_not_flagged() {
        let lines = "First line.\n\nSecond line,\r\n\tindented.";
        let (shown, changed) = shown_body(lines.as_bytes());
        assert_eq!(
            (shown.text.as_str(), changed),
            ("First line.\n\nSecond line,\n indented.", false)
        );
        let issue =
            Item::new("github.com/octo-org/widgets#7", "Widget does not spin").with_fields(json!({
                "repository": "github.com/octo-org/widgets",
                "number": 7,
                "reference": "#7",
                "status": "open",
                "body": "an issue",
            }));
        let alpha = Item::new("github.com/octo/alpha", "octo/alpha").with_fields(json!({
            "repository": "github.com/octo/alpha",
            "default_branch": "main",
        }));
        let asked =
            |action: &str, resource: &str, target: Option<Item>, repo: &str, inputs: Value| {
                ActionRequest::new(action, inputs, json!({ "repositories": [repo] }))
                    .with_resource(Some(resource.into()))
                    .with_target(target)
            };
        for req in [
            asked(
                "comment",
                "issue",
                Some(issue.clone()),
                "octo-org/widgets",
                json!({ "body": lines }),
            ),
            asked(
                "set_state",
                "issue",
                Some(issue),
                "octo-org/widgets",
                json!({ "state": "completed" }),
            ),
            asked(
                "create_issue",
                "issue",
                None,
                "octo/alpha",
                json!({
                    "repository": "github.com/octo/alpha",
                    "title": "Parser crashes on an empty file",
                    "body": lines,
                    "labels": ["bug", "parser"],
                }),
            ),
            asked(
                "open_pull_request",
                "repository",
                Some(alpha),
                "octo/alpha",
                json!({
                    "head": "feature/parser",
                    "base": "main",
                    "title": "Parser reads an empty file",
                    "body": lines,
                    "closes": "github.com/octo/alpha#7",
                }),
            ),
        ] {
            let action = req.action.clone();
            let plan = GitHub
                .plan_action(&GitHubAnswers, req)
                .unwrap_or_else(|e| panic!("{action}: {e:?}"));
            assert!(!words_hide_something(&plan), "{action}: {plan:?}");
            for request in &plan.requests {
                let to = PlannedTarget {
                    host: "api.github.com".into(),
                    path: "/".into(),
                };
                assert!(
                    !shown_request(request, to).hidden_characters,
                    "{action}: {request:?}"
                );
            }
        }
    }

    /// A `POST` with one header `X-Note: value` and the plain body "hello".
    fn shown_with_header(value: &str) -> PlannedRequest {
        let request = HttpRequest::post("https://fixture.invalid/note")
            .with_headers(vec![("X-Note".into(), value.into())])
            .with_body(Some(b"hello".to_vec()));
        let to = PlannedTarget {
            host: "fixture.invalid".into(),
            path: "/note".into(),
        };
        shown_request(&request, to)
    }

    #[test]
    fn a_shown_header_says_when_showing_changed_it() {
        // Plain throughout: nothing changed.
        let plain = shown_with_header("text/plain");
        assert_eq!(plain.headers, [("X-Note".into(), "text/plain".into())]);
        assert!(!plain.hidden_characters);
        // 201 plain characters: cut at 200, the last of them the ellipsis.
        let long = shown_with_header(&"v".repeat(MAX_LINE_CHARS + 1));
        let shown = &long.headers[0].1;
        assert_eq!(shown.chars().count(), MAX_LINE_CHARS);
        assert!(shown.ends_with(smithagents_plugin_protocol::text::ELLIPSIS));
        assert!(long.hidden_characters);
        // White space collapsed or trimmed, which hides nothing: still not
        // what is sent.
        for value in ["a  b", " x", "x "] {
            let shown = shown_with_header(value);
            assert!(shown.hidden_characters, "{value:?}");
        }
        // A hidden character.
        assert!(shown_with_header("a\u{200b}b").hidden_characters);
    }

    #[test]
    fn a_credential_header_longer_than_its_bound_is_refused() {
        let with = |name: String| {
            HttpRequest::post("https://fixture.invalid/note").with_auth(Some(Auth::Header {
                name,
                secret: "key".into(),
            }))
        };
        assert!(credential_within_bound(&with("x".repeat(MAX_CREDENTIAL_HEADER_BYTES))).is_ok());
        assert_eq!(
            credential_within_bound(&with("x".repeat(MAX_CREDENTIAL_HEADER_BYTES + 1)))
                .unwrap_err()
                .to_string(),
            "denied: the auth header's name is longer than 256 bytes"
        );
    }

    #[test]
    fn a_credential_names_its_header_and_its_secrets_keys() {
        let named = |auth: Auth| {
            let c = credential(&auth);
            (c.header, c.secrets)
        };
        assert_eq!(
            named(Auth::Bearer {
                secret: "token".into()
            }),
            ("Authorization".into(), vec!["token".into()])
        );
        assert_eq!(
            named(Auth::Basic {
                user_secret: "user".into(),
                password_secret: "password".into()
            }),
            (
                "Authorization".into(),
                vec!["user".into(), "password".into()]
            )
        );
        assert_eq!(
            named(Auth::Header {
                name: "X-Api-Key".into(),
                secret: "key".into()
            }),
            ("X-Api-Key".into(), vec!["key".into()])
        );
    }
}
