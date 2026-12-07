//! The plugin's four actions (contract 2), all remote: `comment`, on an
//! issue or a pull request, `set_state`, which closes or reopens an issue,
//! `open_pull_request`, on a repository, and `create_issue`, on the issue
//! resource.
//!
//! The plugin only plans them and reads GitHub's answer: each plan holds
//! one write to `https://api.github.com`, which the daemon sends once the
//! owner has approved the plan, as the account of the GitHub sign-in in use
//! then. `set_state` reads the issue first, and the issue's state is the
//! plan's `source_version`, so an issue changed between the proposal and
//! the approval sends nothing; the plan's one detail names the state read,
//! so that the new plan of such a conflict shows what changed.
//! `open_pull_request` makes up to three reads (the head branch, the base
//! branch, the open pull requests between them) and takes the head's commit
//! as its `source_version`; `create_issue` reads nothing. A value the owner
//! typed that a detail shows (a title, a label) is shown [`quoted`], so a
//! hidden character cannot pass for another.
//!
//! A record's `repository` and `number` come from GitHub: each is checked
//! (the repository as a configured one is) before a path is built of them,
//! and a body is written only by the JSON encoder. Of an answer, only these
//! are read: a JSON object's string `message` (cut to 200 characters) and,
//! for the two new actions, the first `errors` entry's `message`; the
//! `html_url` (an `https` address on `github.com`) and `number` of a
//! written or listed record; a branch's `commit.sha`; and, of an open pull
//! request, its `head.ref` and `base.ref`. Any 2xx is GitHub accepting the
//! write, and so an outcome, never an error: a run that read `failed`
//! after its write was done would invite a second one.

use serde_json::{json, Value};
use smithagents_plugin_sdk::text::hidden;
use smithagents_plugin_sdk::{
    ActionOutcome, ActionPlan, ActionRequest, HostApi, HttpMethod, HttpResponse, PluginError,
};

use crate::{checked_url, http, opt_str, valid_repo};

mod create_issue;
mod open_pull_request;

/// `text` as a detail shows a value the owner typed: written as Rust's `{:?}`
/// writes a string (quoted, a control character, a quote and a backslash
/// escaped), then every character [`hidden`] still names written as
/// `\u{<hex>}`. `{:?}` alone keeps six of them (U+115F, U+1160, U+3164 and
/// U+FFA0, the Braille blank U+2800 and U+1D159), which the sheet would show
/// as spaces, so one value could pass for another.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for c in format!("{text:?}").chars() {
        if hidden(c) {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// A record without a repository or a number the plugin can address.
const NO_REPOSITORY: &str = "this record names no repository or number";
/// A record (or input) that names no repository.
const NO_REPOSITORY_ID: &str = "this record names no repository";
/// The detail of every plan that opens something on GitHub.
const OPENED_AS: &str = "Opened as the account of the GitHub sign-in.";
/// The one detail of a comment's plan.
const POSTED_AS: &str = "Posted as the account of the GitHub sign-in.";
/// What a record's `repository` value begins with: the repository's
/// identity ([`crate::identity`]).
const IDENTITY_PREFIX: &str = "github.com/";
/// The most characters of GitHub's `message` a refusal keeps.
const MAX_MESSAGE_CHARS: usize = 200;

/// The issue or pull request a run is on, read from its record and
/// checked: only these parts make a path.
struct Target {
    owner: String,
    name: String,
    number: u64,
    /// The resource the record belongs to, which its outcome syncs.
    resource: &'static str,
}

impl Target {
    /// The run's record as `req` gives it, of one of `resources`. Refused
    /// with [`NO_REPOSITORY`] when it has no `repository` of the form
    /// `github.com/<owner>/<name>`, each part as [`crate::repositories`]
    /// checks a configured one, or no `number` that is a whole number of 1
    /// or more.
    fn of(req: &ActionRequest, resources: &[&'static str]) -> Result<Target, PluginError> {
        let resource = resources
            .iter()
            .copied()
            .find(|kind| req.resource.as_deref() == Some(*kind))
            .ok_or_else(|| refused("the action does not apply to that resource"))?;
        let fields = req
            .target
            .as_ref()
            .map(|item| &item.fields)
            .ok_or_else(|| refused(NO_REPOSITORY))?;
        let (owner, name) = opt_str(fields, "repository")
            .and_then(repository_of)
            .ok_or_else(|| refused(NO_REPOSITORY))?;
        let number = fields
            .get("number")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
            .ok_or_else(|| refused(NO_REPOSITORY))?;
        Ok(Target {
            owner: owner.to_owned(),
            name: name.to_owned(),
            number,
            resource,
        })
    }

    /// `<owner>/<name>`.
    fn repo(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// The issue's address on the API, which a pull request also has.
    fn issue_url(&self) -> String {
        format!(
            "{}repos/{}/{}/issues/{}",
            http::API_PREFIX,
            self.owner,
            self.name,
            self.number
        )
    }
}

/// `(owner, name)` of `github.com/<owner>/<name>`, each part as
/// [`crate::valid_repo`] checks it.
fn repository_of(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(IDENTITY_PREFIX)
        .and_then(|repo| repo.split_once('/'))
        .filter(|(owner, name)| valid_repo(owner, name))
}

fn refused(message: impl Into<String>) -> PluginError {
    PluginError::Refused {
        message: message.into(),
    }
}

/// An input the daemon checks before any call, missing all the same.
fn no_input(key: &str) -> PluginError {
    PluginError::Other {
        message: format!("input {key:?} is missing"),
    }
}

/// The state `set_state` is asked for.
#[derive(Clone, Copy)]
enum State {
    Open,
    Completed,
    NotPlanned,
}

impl State {
    fn of(req: &ActionRequest) -> Result<State, PluginError> {
        match opt_str(&req.inputs, "state") {
            Some("open") => Ok(State::Open),
            Some("completed") => Ok(State::Completed),
            Some("not_planned") => Ok(State::NotPlanned),
            _ => Err(no_input("state")),
        }
    }

    /// The issue's `source_version` when it is already in this state.
    fn version(self) -> &'static str {
        match self {
            State::Open => "open",
            State::Completed => "closed:completed",
            State::NotPlanned => "closed:not_planned",
        }
    }

    /// As a person reads it: `open`, `closed as completed`, `closed as not
    /// planned`.
    fn words(self) -> &'static str {
        match self {
            State::Open => "open",
            State::Completed => "closed as completed",
            State::NotPlanned => "closed as not planned",
        }
    }

    /// What the `PATCH` sends.
    fn body(self) -> Value {
        match self {
            State::Open => json!({ "state": "open" }),
            State::Completed => json!({ "state": "closed", "state_reason": "completed" }),
            State::NotPlanned => json!({ "state": "closed", "state_reason": "not_planned" }),
        }
    }
}

/// The plan of one run of `req.action` ([`Plugin::plan_action`]).
///
/// [`Plugin::plan_action`]: smithagents_plugin_protocol::Plugin::plan_action
pub fn plan(host: &dyn HostApi, req: &ActionRequest) -> Result<ActionPlan, PluginError> {
    match req.action.as_str() {
        "comment" => plan_comment(req),
        "set_state" => plan_set_state(host, req),
        "open_pull_request" => open_pull_request::plan(host, req),
        "create_issue" => create_issue::plan(req),
        other => Err(unknown_action(other)),
    }
}

/// One `POST` of the comment, read from nothing.
fn plan_comment(req: &ActionRequest) -> Result<ActionPlan, PluginError> {
    let target = Target::of(req, &["issue", "pull_request"])?;
    let body = opt_str(&req.inputs, "body").ok_or_else(|| no_input("body"))?;
    Ok(ActionPlan::new(
        format!("Comment on #{} in {}", target.number, target.repo()),
        vec![http::write(
            HttpMethod::Post,
            format!("{}/comments", target.issue_url()),
            &json!({ "body": body }),
        )],
    )
    .with_details(vec![POSTED_AS.into()]))
}

/// The issue read, then one `PATCH` of its state, the state read its
/// `source_version` and, in words, its one detail ([`now`]).
fn plan_set_state(host: &dyn HostApi, req: &ActionRequest) -> Result<ActionPlan, PluginError> {
    let target = Target::of(req, &["issue"])?;
    let asked = State::of(req)?;
    let n = target.number;
    let repo = target.repo();
    let url = target.issue_url();
    let entry = http::get(host, &url, &repo)?.body;
    let unexpected = || PluginError::Other {
        message: format!("{repo}: GitHub sent an unexpected answer"),
    };
    if !entry.is_object() {
        return Err(unexpected());
    }
    // As the issue listing reads it: an entry with `pull_request` is one.
    if entry.get("pull_request").is_some() {
        return Err(refused(format!("#{n} is a pull request")));
    }
    let version = match opt_str(&entry, "state") {
        Some("open") => "open".to_owned(),
        Some("closed") => match opt_str(&entry, "state_reason") {
            Some(reason) => format!("closed:{reason}"),
            None => "closed".to_owned(),
        },
        _ => return Err(unexpected()),
    };
    if version == asked.version() {
        return Err(refused(format!("#{n} is already {}", asked.words())));
    }
    let summary = match asked {
        State::Open => format!("Reopen #{n} in {repo}"),
        State::Completed => format!("Close #{n} in {repo} as completed"),
        State::NotPlanned => format!("Close #{n} in {repo} as not planned"),
    };
    Ok(ActionPlan::new(
        summary,
        vec![http::write(HttpMethod::Patch, url, &asked.body())],
    )
    .with_details(vec![now(n, &version)])
    .with_source_version(Some(version)))
}

/// The detail of a `set_state` plan: the state of issue `n` as it was read,
/// `version` being its `source_version`. A plan asked for again after the
/// issue changed sends the same `PATCH` and differs only in what it was
/// made from, which is not shown; this line is what shows the owner what
/// changed. A reason for closing is outside data: only the two the plugin
/// knows are named, and any other reads `closed`.
fn now(n: u64, version: &str) -> String {
    let state = match version {
        "open" => "open",
        "closed:completed" => "closed as completed",
        "closed:not_planned" => "closed as not planned",
        _ => "closed",
    };
    format!("#{n} is {state} now.")
}

/// What came of a run, from GitHub's answer to its one write
/// ([`Plugin::complete_action`]): 200 or 201 is done, with what was done
/// and its link (`Commented on #<n>`, `Closed #<n> as completed`,
/// `Opened pull request #<n>`, `Opened issue #<n>`, each from the action
/// that ran); any other 2xx is done too, since GitHub accepted the write
/// (`GitHub accepted the request for #<n> (status <s>)`, or, for the two
/// new actions, `GitHub accepted the request to open a pull request` / `an
/// issue (status <s>)`, no link); 401 a rejected token; 403, 404, 410 and
/// 422 a refusal with GitHub's message (and, for the two new actions, its
/// first error); 409 and 412 a conflict; anything else a failure naming
/// the status. Of the answer, only a refusal's reason and a done run's
/// number and link are read.
///
/// [`Plugin::complete_action`]: smithagents_plugin_protocol::Plugin::complete_action
pub fn complete(
    req: &ActionRequest,
    responses: &[HttpResponse],
) -> Result<ActionOutcome, PluginError> {
    let answer = responses.last().ok_or_else(|| PluginError::Other {
        message: "GitHub's answer is missing".into(),
    })?;
    let status = answer.status;
    if req.action == "open_pull_request" {
        return open_pull_request::complete(answer);
    }
    if req.action == "create_issue" {
        return create_issue::complete(answer);
    }
    accepted(answer, message)?;
    let (target, message) = match req.action.as_str() {
        "comment" => {
            let target = Target::of(req, &["issue", "pull_request"])?;
            let message = format!("Commented on #{}", target.number);
            (target, message)
        }
        "set_state" => {
            let target = Target::of(req, &["issue"])?;
            let n = target.number;
            let message = match State::of(req)? {
                State::Open => format!("Reopened #{n}"),
                State::Completed => format!("Closed #{n} as completed"),
                State::NotPlanned => format!("Closed #{n} as not planned"),
            };
            (target, message)
        }
        other => return Err(unknown_action(other)),
    };
    // A 2xx the two endpoints do not document: GitHub accepted the write,
    // and the plugin does not know what its answer holds.
    let (message, url) = match status {
        200 | 201 => (message, link(&answer.body)),
        _ => (
            format!(
                "GitHub accepted the request for #{} (status {status})",
                target.number
            ),
            None,
        ),
    };
    Ok(ActionOutcome::new(message)
        .with_url(url)
        .with_sync(vec![target.resource.to_owned()]))
}

/// GitHub's answer to a write, by its status: Ok for any 2xx; 401 Auth
/// `GitHub rejected the token`; 403, 404, 410 and 422 Refused `GitHub
/// refused: <reason>`, or `GitHub returned status <n>` when `reason` gives
/// none; 409 and 412 Conflict `GitHub returned status <n>`; anything else
/// Http `GitHub returned status <n>`.
fn accepted(answer: &HttpResponse, reason: fn(&[u8]) -> Option<String>) -> Result<(), PluginError> {
    let status = answer.status;
    let returned = || format!("GitHub returned status {status}");
    match status {
        200..=299 => Ok(()),
        401 => Err(PluginError::Auth {
            message: "GitHub rejected the token".into(),
        }),
        403 | 404 | 410 | 422 => Err(refused(match reason(&answer.body) {
            Some(reason) => format!("GitHub refused: {reason}"),
            None => returned(),
        })),
        409 | 412 => Err(PluginError::Conflict {
            message: returned(),
        }),
        _ => Err(PluginError::Http {
            message: returned(),
        }),
    }
}

fn unknown_action(action: &str) -> PluginError {
    PluginError::Other {
        message: format!("unknown action {action:?}"),
    }
}

/// The answer's JSON object, when it is one.
fn object(body: &[u8]) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_slice(body).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// GitHub's `message`: a string member of the answer's object, cut to 200
/// characters; none when nothing of it would be seen (it is blank, or
/// holds only white space and characters that draw nothing, which the
/// daemon takes out of a run's sentence).
fn message(body: &[u8]) -> Option<String> {
    let object = object(body)?;
    let text: String = object
        .get("message")?
        .as_str()?
        .chars()
        .take(MAX_MESSAGE_CHARS)
        .collect();
    let seen = text.chars().any(|c| !c.is_whitespace() && !hidden(c));
    seen.then_some(text)
}

/// GitHub's `message` as [`message`] reads it, then `: ` and the first
/// entry of its `errors` array when that is an object whose string `message`
/// shows something, the two cut to 200 characters together. GitHub often
/// says only `Validation Failed` in `message` and the reason in `errors`.
fn message_and_errors(body: &[u8]) -> Option<String> {
    let text = message(body)?;
    let first = |object: serde_json::Map<String, Value>| {
        let errors = object.get("errors")?.as_array()?;
        Some(errors.first()?.get("message")?.as_str()?.to_owned())
    };
    let detail = object(body)
        .and_then(first)
        .filter(|detail| detail.chars().any(|c| !c.is_whitespace() && !hidden(c)));
    Some(match detail {
        Some(detail) => format!("{text}: {detail}")
            .chars()
            .take(MAX_MESSAGE_CHARS)
            .collect(),
        None => text,
    })
}

/// The answer's `number`: a whole number of 1 or more.
fn number(body: &[u8]) -> Option<u64> {
    object(body)?
        .get("number")?
        .as_u64()
        .filter(|number| *number > 0)
}

/// The answer's `html_url`, kept only when it is a plain `https` address
/// on `github.com` itself (its default port, no user name or password):
/// the plugin knows its service, and a link anywhere else is none.
fn link(body: &[u8]) -> Option<String> {
    github_link(object(body)?.get("html_url")?.as_str()?)
}

/// `raw` when it is a plain `https` address on `github.com` itself: the
/// rule [`link`] applies to an answer's `html_url`.
fn github_link(raw: &str) -> Option<String> {
    let raw = checked_url(raw)?;
    let after = raw.get(8..)?;
    let is_https = raw.len() >= 8 && raw[..8].eq_ignore_ascii_case("https://");
    let authority = after.split(['/', '?', '#']).next()?;
    let github = is_https && authority.eq_ignore_ascii_case("github.com");
    github.then_some(raw)
}
