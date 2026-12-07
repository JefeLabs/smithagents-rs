//! `open_pull_request`: the plan of a pull request from a branch that is
//! already on GitHub.
//!
//! The record (a repository) and the inputs are read and checked first, so
//! a refused input reads nothing. Then three reads, each a `GET` on the
//! API: the head branch, which gives the commit the plan is made from (its
//! `source_version`); the base branch; and the open pull requests from the
//! head into the base, any one of which refuses the plan. The plan holds one
//! `POST` of the pull request, which the daemon sends once the owner has
//! approved it.
//!
//! `closes` names an issue of the same repository: the plan says what GitHub
//! will make of it (it reads a closing word only for a pull request into the
//! default branch), and the body ends with the word.
//!
//! A branch name is typed by the owner: it is checked (no hidden
//! character, no empty, `.` or `..` part, so that no address the host
//! resolves leaves the repository) and percent-encoded in every address,
//! and written as typed in the request's body by the JSON encoder. An
//! answer is read only for a branch's commit, an open pull request's
//! branches, number and link, and (by the writes' mapping in the parent
//! module) GitHub's own refusal.

use serde_json::{Map, Value};
use smithagents_plugin_sdk::text;
use smithagents_plugin_sdk::{
    ActionOutcome, ActionPlan, ActionRequest, HostApi, HttpMethod, HttpRequest, HttpResponse,
    PluginError,
};

use super::{
    accepted, github_link, link, message_and_errors, no_input, number, quoted, refused,
    repository_of, NO_REPOSITORY_ID, OPENED_AS,
};
use crate::{http, opt_str, truncate_title};

/// The most bytes of a branch name GitHub takes.
const MAX_BRANCH_BYTES: usize = 1024;
/// The most characters of a refused name the refusal shows.
const MAX_SHOWN_NAME_CHARS: usize = 200;

/// What a run asks for, read from its record and inputs and checked before
/// any read.
struct Asked<'a> {
    owner: &'a str,
    name: &'a str,
    head: &'a str,
    base: &'a str,
    title: &'a str,
    body: &'a str,
    draft: bool,
    /// The issue the pull request closes, a whole number of 1 or more.
    closes: Option<u64>,
    /// The record's default branch: a string that is not empty.
    default_branch: Option<&'a str>,
}

impl<'a> Asked<'a> {
    /// The run's repository from its record, then `head`, `base`, `title`
    /// and `closes`, each checked, in that order.
    fn of(req: &'a ActionRequest) -> Result<Asked<'a>, PluginError> {
        if req.resource.as_deref() != Some("repository") {
            return Err(refused("the action does not apply to that resource"));
        }
        let (owner, name) = req
            .target
            .as_ref()
            .and_then(|item| repository_of(&item.id))
            .ok_or_else(|| refused(NO_REPOSITORY_ID))?;
        Ok(Asked {
            owner,
            name,
            head: branch(&req.inputs, "head")?,
            base: branch(&req.inputs, "base")?,
            title: opt_str(&req.inputs, "title").ok_or_else(|| no_input("title"))?,
            body: opt_str(&req.inputs, "body").unwrap_or(""),
            draft: req.inputs.get("draft") == Some(&Value::Bool(true)),
            closes: closes(req, owner, name)?,
            default_branch: req
                .target
                .as_ref()
                .and_then(|item| opt_str(&item.fields, "default_branch"))
                .filter(|branch| !branch.is_empty()),
        })
    }

    /// The details the owner reads, in order: where the head is, whose
    /// account opens it, the title, a draft, and what `closes` will do.
    fn details(&self, sha: &str) -> Vec<String> {
        let mut details = vec![
            format!(
                "{} is at {} on GitHub now.",
                self.head,
                sha.chars().take(7).collect::<String>()
            ),
            OPENED_AS.to_owned(),
            truncate_title(&format!("Titled {}.", quoted(self.title))),
        ];
        if self.draft {
            details.push("As a draft.".into());
        }
        if let Some(n) = self.closes {
            details.push(closes_detail(n, self.base, self.default_branch));
        }
        details
    }

    /// `<owner>/<name>`.
    fn repo(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// The address of a repository's `path` on the API.
    fn url(&self, path: &str) -> String {
        format!(
            "{}repos/{}/{}/{path}",
            http::API_PREFIX,
            self.owner,
            self.name
        )
    }

    /// The address of the branch `name`.
    fn branch_url(&self, name: &str) -> String {
        self.url(&format!("branches/{}", encoded(name)))
    }

    /// The address of the open pull requests from the head into the base.
    fn pulls_url(&self) -> String {
        self.url(&format!(
            "pulls?state=open&head={}:{}&base={}&per_page=1",
            self.owner,
            encoded(self.head),
            encoded(self.base)
        ))
    }

    /// The one request of the plan: the pull request's members in the order
    /// the plan's tests list them (the JSON encoder decides what is sent).
    fn request(&self) -> HttpRequest {
        let mut members = Map::new();
        members.insert("title".into(), self.title.into());
        members.insert("head".into(), self.head.into());
        members.insert("base".into(), self.base.into());
        let body = match self.closes {
            Some(n) => format!("{}\n\nCloses #{n}", self.body),
            None => self.body.to_owned(),
        };
        members.insert("body".into(), body.into());
        members.insert("draft".into(), self.draft.into());
        http::write(HttpMethod::Post, self.url("pulls"), &Value::Object(members))
    }
}

/// The plan of one run of `open_pull_request`.
pub(super) fn plan(host: &dyn HostApi, req: &ActionRequest) -> Result<ActionPlan, PluginError> {
    let asked = Asked::of(req)?;
    let repo = asked.repo();
    let sha = head_commit(host, &asked, &repo)?;
    if http::find(host, &asked.branch_url(asked.base), &repo)?.is_none() {
        return Err(refused(format!(
            "{} is not a branch of {repo} on GitHub.",
            asked.base
        )));
    }
    let open = http::get(host, &asked.pulls_url(), &repo)?.body;
    let list = open.as_array().ok_or_else(|| unexpected(&repo))?;
    if let Some(entry) = same_branches(list, asked.head, asked.base) {
        return Err(already_open(entry, asked.head, asked.base));
    }
    let details = asked.details(&sha);
    Ok(ActionPlan::new(
        format!(
            "Open a pull request in {repo}: {} into {}",
            asked.head, asked.base
        ),
        vec![asked.request()],
    )
    .with_details(details)
    .with_source_version(Some(sha)))
}

/// What came of the run from GitHub's answer to the `POST`: a refusal or
/// failure as the writes' mapping makes it, with GitHub's reason read from its
/// `message` and the first of its `errors`; done on any 2xx, since GitHub
/// accepted the write. A 200 or 201 names the pull request and links it; any
/// other 2xx says only that GitHub accepted the request.
pub(super) fn complete(answer: &HttpResponse) -> Result<ActionOutcome, PluginError> {
    accepted(answer, message_and_errors)?;
    let sync = vec!["pull_request".to_owned()];
    Ok(match answer.status {
        200 | 201 => ActionOutcome::new(match number(&answer.body) {
            Some(n) => format!("Opened pull request #{n}"),
            None => "Opened a pull request".to_owned(),
        })
        .with_url(link(&answer.body)),
        status => ActionOutcome::new(format!(
            "GitHub accepted the request to open a pull request (status {status})"
        )),
    }
    .with_sync(sync))
}

/// The value of `key`, a branch name: 1 to 1,024 bytes, no hidden character
/// (`text::hidden`, which includes every control character) and no
/// `/`-separated part that is empty, `.` or `..`.
fn branch<'a>(inputs: &'a Value, key: &str) -> Result<&'a str, PluginError> {
    let name = opt_str(inputs, key).ok_or_else(|| no_input(key))?;
    let fine = (1..=MAX_BRANCH_BYTES).contains(&name.len())
        && !name.chars().any(text::hidden)
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."));
    if fine {
        Ok(name)
    } else {
        Err(not_a_branch(name))
    }
}

/// The `closes` input: absent or null is no closing; else exactly
/// `github.com/<owner>/<name>#<n>` of the run's own repository, `<n>` ASCII
/// digits making a whole number of 1 or more.
fn closes(req: &ActionRequest, owner: &str, name: &str) -> Result<Option<u64>, PluginError> {
    let value = match req.inputs.get("closes") {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => value,
    };
    let number = value
        .as_str()
        .and_then(|text| text.strip_prefix(&format!("github.com/{owner}/{name}#")))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u64>().ok())
        .filter(|n| *n > 0);
    match number {
        Some(n) => Ok(Some(n)),
        None => Err(refused(format!(
            "The issue to close is not in {owner}/{name}."
        ))),
    }
}

/// What GitHub will make of the closing word, by the base and the record's
/// default branch: it reads the word only in a pull request into the default
/// branch.
fn closes_detail(n: u64, base: &str, default_branch: Option<&str>) -> String {
    truncate_title(&match default_branch {
        Some(default) if default == base => format!("It closes #{n} when it merges."),
        Some(default) => {
            format!("GitHub closes #{n} only when a pull request merges into {default}.")
        }
        None => format!(
            "GitHub closes #{n} only if this pull request merges into the repository's default branch."
        ),
    })
}

/// The refusal of a `head` or `base` that is no branch name: `name`'s first
/// 200 characters written by [`quoted`], so no hidden character shows as a
/// blank, then the rule.
fn not_a_branch(name: &str) -> PluginError {
    let shown: String = name.chars().take(MAX_SHOWN_NAME_CHARS).collect();
    refused(format!(
        "{} is not a branch name GitHub can take: it must be 1 to 1,024 bytes, \
         with no control or hidden character and no part that is empty, \".\" or \"..\".",
        super::quoted(&shown)
    ))
}

/// The commit the head branch is at on GitHub: 40 hex digits, else the
/// answer is not one the plugin knows. A head that GitHub does not have is
/// refused, since it has not been pushed or delivered yet.
fn head_commit(host: &dyn HostApi, asked: &Asked<'_>, repo: &str) -> Result<String, PluginError> {
    let found = http::find(host, &asked.branch_url(asked.head), repo)?.ok_or_else(|| {
        refused(format!(
            "{} is not on GitHub in {repo}: push or deliver it first.",
            asked.head
        ))
    })?;
    found
        .body
        .get("commit")
        .and_then(|commit| opt_str(commit, "sha"))
        .filter(|sha| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or_else(|| unexpected(repo))
}

/// An answer of a shape the plugin does not know.
fn unexpected(repo: &str) -> PluginError {
    PluginError::Other {
        message: format!("{repo}: GitHub sent an unexpected answer"),
    }
}

/// `text` with every byte but `A-Za-z0-9-._~/` written `%XX`, upper-case hex.
fn encoded(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// The first entry of GitHub's list that is an open pull request from `head`
/// into `base` by its own `head.ref` and `base.ref`: GitHub's filter is not
/// trusted to have matched them, and an entry that does not say is none.
fn same_branches<'v>(list: &'v [Value], head: &str, base: &str) -> Option<&'v Value> {
    let named =
        |entry: &'v Value, side: &str| -> Option<&'v str> { entry.get(side)?.get("ref")?.as_str() };
    list.iter()
        .find(|entry| named(entry, "head") == Some(head) && named(entry, "base") == Some(base))
}

/// The refusal for the open pull request `entry`: its number and its link,
/// each when the plugin keeps it.
fn already_open(entry: &Value, head: &str, base: &str) -> PluginError {
    let number = entry
        .get("number")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0);
    let subject = match number {
        Some(n) => format!("Pull request #{n}"),
        None => "A pull request".to_owned(),
    };
    let mut message = format!("{subject} from {head} into {base} is open already");
    if let Some(link) = opt_str(entry, "html_url").and_then(github_link) {
        message.push_str(": ");
        message.push_str(&link);
    }
    message.push('.');
    refused(message)
}
