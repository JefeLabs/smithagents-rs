//! The `branch` resource: every branch of each repository, a page at a time.
//!
//! A listing reads all of one repository's pages before the next repository,
//! and ends after the last page of the last one. It then saw every branch
//! there is, so it is a complete snapshot: a branch it did not see is gone.

use serde_json::{json, Value};
use smithagents_plugin_protocol::{HostApi, Item, PluginError, SyncPage};

use crate::cursor::Cursor;
use crate::http::{refused_next, Next};
use crate::{
    boolean, checked_url, fields, http, identity, opt_str, truncate_title, Upserts, MAX_ENTRIES,
    MAX_TEXT,
};

/// The branch's page on GitHub, its name encoded part by part so that a `/`
/// in it stays a separator and anything else is escaped.
fn tree_url(repo: &str, branch: &str) -> Option<String> {
    let mut url = url::Url::parse("https://github.com/").ok()?;
    url.path_segments_mut()
        .ok()?
        .extend(repo.split('/'))
        .push("tree")
        .extend(branch.split('/'));
    checked_url(url.as_str())
}

/// A branch without a name, or with one longer than 1 KiB, is skipped: a
/// name cut short would be another branch's id.
fn item(repo: &str, entry: &Value) -> Option<Item> {
    let name = opt_str(entry, "name").filter(|n| !n.is_empty() && n.len() <= MAX_TEXT)?;
    let commit = entry
        .get("commit")
        .and_then(|c| opt_str(c, "sha"))
        .filter(|sha| sha.len() <= MAX_TEXT);
    let parent = identity(repo);
    Some(Item {
        id: format!("{parent}@{name}"),
        title: truncate_title(name),
        url: tree_url(repo, name),
        updated_at: None,
        version: commit.map(str::to_string),
        fields: fields([
            ("repository", Some(json!(parent))),
            ("branch", Some(json!(name))),
            ("protected", boolean(entry, "protected")),
            ("commit", commit.map(|sha| json!(sha))),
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
    let url = cursor
        .next
        .clone()
        .unwrap_or_else(|| format!("{}repos/{repo}/branches?per_page=100", http::API_PREFIX));
    let fetched = http::get(host, &url, &repo)?;
    let entries = fetched.body.as_array().ok_or_else(|| PluginError::Other {
        message: format!("{repo}: GitHub sent an unexpected answer"),
    })?;
    let mut upserts = Upserts::default();
    for entry in entries.iter().take(MAX_ENTRIES) {
        upserts.push(item(&repo, entry));
    }
    let done = match fetched.next {
        Next::Url(next) => {
            cursor.continue_repo(next, None);
            false
        }
        Next::Refused => return Err(refused_next(&repo)),
        Next::None => cursor.finish_repo(&repo, repos.len(), None),
    };
    Ok(SyncPage {
        upserts: upserts.items,
        deletes: Vec::new(),
        next_cursor: Some(cursor.encode()?),
        done,
        // As for repositories: every page of every configured repository was
        // read since the listing began at the first one.
        snapshot_complete: done,
    })
}
