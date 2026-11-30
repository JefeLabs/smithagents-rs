//! The `pull_request` resource: newest update first, stopping at the mark.

use serde_json::{json, Value};
use smithagents_plugin_protocol::{HostApi, Item, PluginError, SyncPage};

use crate::cursor::{keep_newest, normalize_ts, Cursor};
use crate::http::{refused_next, Next};
use crate::{
    datetime, fields, http, identity, labels, logins, nested, opt_str, parse_time, plausible,
    truncate_title, web_url, Upserts, MAX_ENTRIES,
};

/// Where the change stands: merged once GitHub gives it a merge time,
/// otherwise a draft, open or closed. None when `state` is neither open nor
/// closed.
fn status(entry: &Value) -> Option<&'static str> {
    if opt_str(entry, "merged_at").is_some() {
        return Some("merged");
    }
    match opt_str(entry, "state")? {
        "open" if entry.get("draft").and_then(Value::as_bool) == Some(true) => Some("draft"),
        "open" => Some("open"),
        "closed" => Some("closed"),
        _ => None,
    }
}

/// The `branch` of a pull request of `repo`: the head's branch name
/// (`head.ref`) only when the head is in the base repository itself
/// (`head.repo.full_name` is the base's, `base.repo.full_name`, else the
/// repository listed, ASCII case ignored). For a fork's head, or one whose
/// repository is gone, GitHub's own label (`head.label`, `owner:ref`): no
/// valid branch name, so no local branch of the base repository is taken
/// for the fork's branch of the same name.
fn head_branch(repo: &str, entry: &Value) -> Option<Value> {
    let head = entry.get("head")?;
    let base = entry
        .get("base")
        .and_then(|base| base.get("repo"))
        .and_then(|repo| opt_str(repo, "full_name"))
        .unwrap_or(repo);
    let same = head
        .get("repo")
        .and_then(|repo| opt_str(repo, "full_name"))
        .is_some_and(|name| name.eq_ignore_ascii_case(base));
    nested(entry, "head", if same { "ref" } else { "label" })
}

fn item(repo: &str, entry: &Value) -> Option<Item> {
    let n = entry.get("number")?.as_u64()?;
    let updated = opt_str(entry, "updated_at");
    let parent = identity(repo);
    Some(Item {
        id: format!("{parent}#{n}"),
        title: truncate_title(opt_str(entry, "title").unwrap_or("(no title)")),
        url: web_url(entry),
        updated_at: updated.and_then(parse_time),
        version: updated.map(str::to_string).filter(|v| v.len() <= 1024),
        fields: fields([
            ("repository", Some(json!(parent))),
            ("number", Some(json!(n))),
            ("reference", Some(json!(format!("#{n}")))),
            ("status", status(entry).map(|s| json!(s))),
            ("author", nested(entry, "user", "login")),
            ("assignees", logins(entry, "assignees")),
            ("labels", labels(entry)),
            ("reviewers", logins(entry, "requested_reviewers")),
            ("branch", head_branch(repo, entry)),
            ("base_branch", nested(entry, "base", "ref")),
            ("created_at", datetime(entry, "created_at")),
            ("closed_at", datetime(entry, "closed_at")),
            ("merged_at", datetime(entry, "merged_at")),
        ]),
    })
}

pub fn sync(
    host: &dyn HostApi,
    repos: &[String],
    raw_cursor: Option<&str>,
) -> Result<SyncPage, PluginError> {
    let mut cursor = Cursor::load(raw_cursor, repos);
    let repo = repos[cursor.repo].clone();
    let url = cursor.next.clone().unwrap_or_else(|| {
        format!(
            "{}repos/{repo}/pulls?state=all&sort=updated&direction=desc&per_page=100",
            http::API_PREFIX
        )
    });
    let fetched = http::get(host, &url, &repo)?;
    let entries = fetched.body.as_array().ok_or_else(|| PluginError::Other {
        message: format!("{repo}: GitHub sent an unexpected answer"),
    })?;
    let mark = cursor.mark(&repo).map(str::to_string);
    let mut newest = cursor.pending.take();
    let mut upserts = Upserts::default();
    let mut reached_mark = false;
    for entry in entries.iter().take(MAX_ENTRIES) {
        let updated = opt_str(entry, "updated_at");
        if let Some(ts) = updated.and_then(normalize_ts) {
            // Strictly older than the mark: everything after it is too. Equal
            // entries are read again, so an update in the mark's own second
            // is never lost.
            if mark.as_deref().is_some_and(|m| ts.as_str() < m) {
                reached_mark = true;
                break;
            }
            if plausible(&ts, fetched.now) {
                keep_newest(&mut newest, ts);
            }
        }
        // Without a usable timestamp the entry is kept but moves nothing.
        upserts.push(item(&repo, entry));
    }
    let next = if reached_mark {
        Next::None
    } else {
        fetched.next
    };
    let done = match next {
        Next::Url(next) => {
            cursor.continue_repo(next, newest);
            false
        }
        Next::Refused => return Err(refused_next(&repo)),
        Next::None => cursor.finish_repo(&repo, repos.len(), newest),
    };
    Ok(SyncPage {
        upserts: upserts.items,
        deletes: Vec::new(),
        next_cursor: Some(cursor.encode()?),
        done,
        snapshot_complete: false,
    })
}
