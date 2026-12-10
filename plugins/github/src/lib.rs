//! The GitHub plugin: repositories, branches, issues and pull requests,
//! and four actions on them.
//!
//! Pure logic over the plugin contract. It sees only a [`HostApi`]; the token
//! never reaches it, requests ask the host to attach the `token` secret. Each
//! `sync` call makes one HTTP request and returns one page. The plugin's own
//! requests only read.
//!
//! Its manifest also makes it the host of `github.com` (`[provides.host]`):
//! git may be given the `token` secret for that host, and an agent's pull
//! request is opened with `open_pull_request`. A repository record's
//! `clone_url` is its address for a clone. The plugin itself never runs git
//! and never sees the token.
//!
//! Every record's `fields` fit the types `plugin.toml` declares for them: the
//! daemon refuses a whole page when one record does not, so a value GitHub
//! leaves out, or gives in another form, is left out here too.
//!
//! Its actions (`comment` on an issue or a pull request, `set_state`, which
//! closes or reopens an issue, `open_pull_request` on a repository and
//! `create_issue` on the issue resource) write to GitHub, and the plugin sends
//! neither: it plans each write ([`Plugin::plan_action`]), the daemon sends
//! the plan once the owner has approved it, and the plugin reads GitHub's
//! answer ([`Plugin::complete_action`]).

mod actions;
mod branches;
mod cursor;
mod http;
mod issues;
mod pulls;
mod repos;

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use cursor::Cursor;
use serde_json::{json, Value};
use smithagents_plugin_sdk::{
    is_web_url, HostApi, Item, Plugin, PluginError, SyncPage, SyncRequest, MAX_FIELDS_BYTES,
    MAX_TITLE_CHARS, MAX_URL_BYTES,
};

/// A sanity cap; what a cursor can actually hold (a mark per repository in
/// 4 KiB) is checked against the configured names by `Cursor::check_fits`.
const MAX_REPOSITORIES: usize = 50;
/// Entries taken from one response, however many it holds.
pub(crate) const MAX_ENTRIES: usize = 500;
pub(crate) const MAX_TEXT: usize = 1024;
pub(crate) const MAX_DESCRIPTION: usize = 2048;
/// An issue's `body`, in bytes.
pub(crate) const MAX_BODY: usize = 16 * 1024;
/// The tags of one `tags` value, and the characters of one tag: the
/// contract's limits, past which the daemon refuses the record.
const MAX_TAGS: usize = 50;
const MAX_TAG_CHARS: usize = 128;

/// One resource's sync over the validated repositories and the saved cursor.
type ResourceSync = fn(&dyn HostApi, &[String], Option<&str>) -> Result<SyncPage, PluginError>;

#[derive(Debug, Default, Clone, Copy)]
pub struct GitHub;

/// A repository's identity, which is its record's id and the `repository`
/// value of every record under it: `github.com/<owner>/<name>` in lower
/// case, since GitHub's names ignore case.
pub(crate) fn identity(repo: &str) -> String {
    format!("github.com/{}", repo.to_ascii_lowercase())
}

fn settings_error(message: String) -> PluginError {
    PluginError::Settings { message }
}

/// The most characters of an owner's and of a repository's name.
const MAX_OWNER: usize = 39;
const MAX_NAME: usize = 100;

/// Whether `owner` and `name` are a repository's: the one check, for a
/// configured repository and for the repository a record of an action
/// names, so that a path is only ever built of parts checked the same way.
fn valid_repo(owner: &str, name: &str) -> bool {
    valid_part(owner, MAX_OWNER) && valid_part(name, MAX_NAME)
}

fn valid_part(part: &str, max: usize) -> bool {
    !part.is_empty()
        && part.len() <= max
        && part != "."
        && part != ".."
        && part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

/// The configured repositories, validated, de-duplicated and sorted.
fn repositories(settings: &Value) -> Result<Vec<String>, PluginError> {
    let list = settings
        .get("repositories")
        .and_then(Value::as_array)
        .ok_or_else(|| settings_error("repositories must be a list of owner/name".into()))?;
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let text = entry
            .as_str()
            .ok_or_else(|| settings_error("repositories must be a list of owner/name".into()))?;
        let valid = text
            .split_once('/')
            .is_some_and(|(owner, name)| valid_repo(owner, name));
        if !valid {
            let shown: String = text.chars().take(60).collect();
            return Err(settings_error(format!(
                "{shown:?} is not a repository: write it as owner/name"
            )));
        }
        out.push(text.to_string());
    }
    // GitHub names are case-insensitive: keep the first spelling given.
    let mut seen = HashSet::new();
    out.retain(|name| seen.insert(name.to_ascii_lowercase()));
    out.sort();
    if out.len() > MAX_REPOSITORIES {
        return Err(settings_error(format!(
            "too many repositories: {} (at most {MAX_REPOSITORIES})",
            out.len()
        )));
    }
    Cursor::check_fits(&out)?;
    Ok(out)
}

impl Plugin for GitHub {
    fn supports_actions(&self) -> bool {
        true
    }

    fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
        let sync_fn: ResourceSync = match req.resource.as_str() {
            "repository" => repos::sync,
            "branch" => branches::sync,
            "issue" => issues::sync,
            "pull_request" => pulls::sync,
            other => {
                return Err(PluginError::Other {
                    message: format!("unknown resource {other:?}"),
                })
            }
        };
        let repos = repositories(&req.settings)?;
        if repos.is_empty() {
            // The user configured nothing: for repositories and their
            // branches that is a complete (empty) listing; the others never
            // delete.
            return Ok(SyncPage::empty_done(matches!(
                req.resource.as_str(),
                "repository" | "branch"
            )));
        }
        sync_fn(host, &repos, req.cursor.as_deref())
    }

    fn plan_action(
        &self,
        host: &dyn HostApi,
        req: smithagents_plugin_sdk::ActionRequest,
    ) -> Result<smithagents_plugin_sdk::ActionPlan, PluginError> {
        actions::plan(host, &req)
    }

    fn complete_action(
        &self,
        _host: &dyn HostApi,
        req: smithagents_plugin_sdk::ActionRequest,
        _plan: smithagents_plugin_sdk::ActionPlan,
        responses: Vec<smithagents_plugin_sdk::HttpResponse>,
    ) -> Result<smithagents_plugin_sdk::ActionOutcome, PluginError> {
        actions::complete(&req, &responses)
    }
}

// Small readers shared by the resources.

pub(crate) fn opt_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// The entry's `html_url` when it is a plain absolute http(s) URL the contract
/// accepts; otherwise none, so an odd value never invalidates a whole page.
pub(crate) fn web_url(entry: &Value) -> Option<String> {
    checked_url(opt_str(entry, "html_url")?)
}

/// `raw` when it is a plain absolute http(s) URL the contract accepts.
pub(crate) fn checked_url(raw: &str) -> Option<String> {
    (raw.len() <= MAX_URL_BYTES && is_web_url(raw)).then(|| raw.to_string())
}

pub(crate) fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

pub(crate) fn truncate_title(title: &str) -> String {
    title.chars().take(MAX_TITLE_CHARS).collect()
}

/// `s` cut to at most `max` bytes on a character boundary.
pub(crate) fn cap(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// An item's `fields`: each key with a value, and no key without one, which
/// the daemon reads as "no value".
pub(crate) fn fields<const N: usize>(pairs: [(&str, Option<Value>); N]) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?)))
            .collect(),
    )
}

// Readers of one value of a declared type: none when GitHub gave none, or
// gave something of another kind. Nothing nested is ever copied.

/// A `text` value: the string `entry[key]`, cut to `max` bytes.
pub(crate) fn string(entry: &Value, key: &str, max: usize) -> Option<Value> {
    opt_str(entry, key).map(|s| json!(cap(s, max)))
}

/// A `number` value: `entry[key]` when it is a finite number.
pub(crate) fn number(entry: &Value, key: &str) -> Option<Value> {
    entry
        .get(key)
        .filter(|v| v.as_f64().is_some_and(f64::is_finite))
        .cloned()
}

/// A `bool` value: `entry[key]` when it is true or false.
pub(crate) fn boolean(entry: &Value, key: &str) -> Option<Value> {
    entry.get(key).filter(|v| v.is_boolean()).cloned()
}

/// A `datetime` value: `entry[key]` when it is an RFC 3339 time, as GitHub
/// wrote it.
pub(crate) fn datetime(entry: &Value, key: &str) -> Option<Value> {
    opt_str(entry, key)
        .filter(|raw| DateTime::parse_from_rfc3339(raw).is_ok())
        .map(|raw| json!(raw))
}

/// A `text` value from a nested `entry[outer][inner]` string, cut to 1 KiB.
pub(crate) fn nested(entry: &Value, outer: &str, inner: &str) -> Option<Value> {
    string(entry.get(outer)?, inner, MAX_TEXT)
}

/// A `tags` value the contract accepts: the first 50 names, each cut to 128
/// characters. One record with more labels than that must not stop its
/// resource's listing, which a value that does not fit would.
pub(crate) fn tags<'a>(names: impl IntoIterator<Item = &'a str>) -> Value {
    let kept: Vec<String> = names
        .into_iter()
        .take(MAX_TAGS)
        .map(|name| name.chars().take(MAX_TAG_CHARS).collect())
        .collect();
    json!(kept)
}

/// Label names, when `entry` has a list of them; GitHub sends objects,
/// older shapes send plain strings.
pub(crate) fn labels(entry: &Value) -> Option<Value> {
    let list = entry.get("labels")?.as_array()?;
    Some(tags(
        list.iter()
            .filter_map(|l| l.as_str().or_else(|| opt_str(l, "name"))),
    ))
}

/// The `login` of each user under `key`, when `entry` has a list of them.
pub(crate) fn logins(entry: &Value, key: &str) -> Option<Value> {
    let list = entry.get(key)?.as_array()?;
    Some(tags(list.iter().filter_map(|u| opt_str(u, "login"))))
}

/// The items of one page: no repeated id, nothing over the contract's size.
#[derive(Default)]
pub(crate) struct Upserts {
    pub items: Vec<Item>,
    seen: HashSet<String>,
}

impl Upserts {
    pub fn push(&mut self, item: Option<Item>) {
        let Some(item) = item else { return };
        let size = serde_json::to_vec(&item.fields).map_or(usize::MAX, |v| v.len());
        if size > MAX_FIELDS_BYTES || !self.seen.insert(item.id.clone()) {
            return;
        }
        self.items.push(item);
    }
}

/// Whether a timestamp may move the mark: not more than a day ahead of the
/// response's own clock. Without a usable clock nothing moves the mark; the
/// next run simply reads from the old one again.
pub(crate) fn plausible(ts: &str, now: Option<DateTime<Utc>>) -> bool {
    let limit = now.and_then(|n| n.checked_add_signed(Duration::hours(24)));
    parse_time(ts)
        .zip(limit)
        .is_some_and(|(ts, limit)| ts <= limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(value: &Value) -> Vec<&str> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect()
    }

    #[test]
    fn tags_keep_the_first_fifty() {
        let names: Vec<String> = (0..51).map(|i| format!("t{i}")).collect();
        let value = tags(names.iter().map(String::as_str));
        let expected: Vec<&str> = names[..50].iter().map(String::as_str).collect();
        assert_eq!(kept(&value), expected);
        let fifty = tags(names[..50].iter().map(String::as_str));
        assert_eq!(fifty, value);
        assert_eq!(tags([]), json!([]));
    }

    #[test]
    fn a_tag_longer_than_128_characters_is_cut_on_a_character_boundary() {
        // Two-byte characters: a cut by bytes would split one or keep 64.
        let at_limit = "é".repeat(128);
        let past = format!("{}ü", "é".repeat(128));
        let four_bytes = "\u{1d11e}".repeat(200);
        let value = tags([at_limit.as_str(), past.as_str(), four_bytes.as_str(), ""]);
        let out = kept(&value);
        assert_eq!(out[0], at_limit);
        assert_eq!(out[1], at_limit, "the 129th character is dropped");
        assert_eq!(out[2], "\u{1d11e}".repeat(128));
        assert_eq!(out[3], "", "a short tag is kept as it is");
    }

    #[test]
    fn identity_is_the_lower_case_host_owner_and_name() {
        assert_eq!(identity("Octo/Alpha"), "github.com/octo/alpha");
        assert_eq!(identity("octo/alpha.js"), "github.com/octo/alpha.js");
    }

    #[test]
    fn a_value_of_another_kind_is_no_value() {
        let entry = json!({
            "n": 3, "f": 1.5, "s": "x", "b": true, "t": "2026-01-01T00:00:00+02:00",
            "null": null, "list": [1], "obj": {"a": 1}, "bad_time": "2026-02-30T00:00:00Z",
        });
        assert_eq!(number(&entry, "n"), Some(json!(3)));
        assert_eq!(number(&entry, "f"), Some(json!(1.5)));
        assert_eq!(boolean(&entry, "b"), Some(json!(true)));
        assert_eq!(
            datetime(&entry, "t"),
            Some(json!("2026-01-01T00:00:00+02:00"))
        );
        for key in ["s", "b", "null", "list", "obj", "missing"] {
            assert_eq!(number(&entry, key), None, "{key}");
        }
        for key in ["n", "s", "null", "list", "obj"] {
            assert_eq!(boolean(&entry, key), None, "{key}");
        }
        for key in ["n", "s", "null", "list", "bad_time"] {
            assert_eq!(datetime(&entry, key), None, "{key}");
        }
        assert_eq!(string(&entry, "n", 10), None);
        assert_eq!(nested(&entry, "obj", "a"), None);
        assert_eq!(labels(&json!({"labels": null})), None);
        assert_eq!(
            logins(&json!({"assignees": {"login": "a"}}), "assignees"),
            None
        );
        assert_eq!(
            fields([("a", Some(json!(1))), ("b", None)]),
            json!({"a": 1})
        );
    }

    #[test]
    fn plausible_never_overflows_and_needs_a_clock() {
        assert!(!plausible(
            "2026-01-01T00:00:00Z",
            Some(DateTime::<Utc>::MAX_UTC)
        ));
        assert!(!plausible("2026-01-01T00:00:00Z", None));
        let now = parse_time("2026-11-26T10:00:00Z");
        assert!(plausible("2026-11-27T09:00:00Z", now));
        assert!(!plausible("2026-11-27T11:00:00Z", now));
    }
}
