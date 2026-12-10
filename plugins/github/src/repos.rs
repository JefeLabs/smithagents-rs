//! The `repository` resource: one repository per call, with GitHub's clone
//! address when it is the repository's own.

use serde_json::{json, Value};
use smithagents_plugin_sdk::{HostApi, Item, PluginError, SyncPage};

use crate::cursor::{normalize_ts, Cursor};
use crate::{
    boolean, datetime, fields, http, identity, number, opt_str, parse_time, string, truncate_title,
    web_url, MAX_DESCRIPTION, MAX_TEXT,
};

/// GitHub's `clone_url` for `repo` (a configured `owner/name`), as GitHub
/// wrote it, when it is `https://github.com/<owner>/<name>.git` for that
/// very repository, its name spelled in any case. Anything else (another
/// repository or host, a user, a port, a query, plain http, an ssh form) is
/// left out.
fn clone_url(repo: &str, body: &Value) -> Option<Value> {
    let url = opt_str(body, "clone_url")?;
    let path = url
        .strip_prefix("https://github.com/")?
        .strip_suffix(".git")?;
    path.eq_ignore_ascii_case(repo).then(|| json!(url))
}

fn item(repo: &str, body: &Value) -> Item {
    let updated = opt_str(body, "updated_at");
    let id = identity(repo);
    Item::new(id.clone(), truncate_title(repo))
        .with_url(web_url(body))
        .with_updated_at(updated.and_then(parse_time))
        .with_version(updated.and_then(normalize_ts))
        .with_fields(fields([
            ("repository", Some(json!(id))),
            ("description", string(body, "description", MAX_DESCRIPTION)),
            ("private", boolean(body, "private")),
            ("archived", boolean(body, "archived")),
            ("default_branch", string(body, "default_branch", MAX_TEXT)),
            ("open_issues", number(body, "open_issues_count")),
            ("stars", number(body, "stargazers_count")),
            ("pushed_at", datetime(body, "pushed_at")),
            ("clone_url", clone_url(repo, body)),
        ]))
}

pub fn sync(
    host: &dyn HostApi,
    repos: &[String],
    raw_cursor: Option<&str>,
) -> Result<SyncPage, PluginError> {
    let mut cursor = Cursor::load(raw_cursor, repos);
    let repo = &repos[cursor.repo];
    let fetched = http::get(host, &format!("{}repos/{repo}", http::API_PREFIX), repo)?;
    if !fetched.body.is_object() {
        return Err(PluginError::Other {
            message: format!("{repo}: GitHub sent an unexpected answer"),
        });
    }
    let upserts = vec![item(repo, &fetched.body)];
    let done = cursor.finish_repo(repo, repos.len(), None);
    Ok(SyncPage::new(upserts)
        .with_next_cursor(Some(cursor.encode()?))
        .with_done(done)
        // Every configured repository was seen since the listing began, which
        // is at the first one: the cursor only moves forward from there.
        .with_snapshot_complete(done))
}
