//! The `repository` resource: one repository per call.

use serde_json::{json, Value};
use smithagents_plugin_protocol::{HostApi, Item, PluginError, SyncPage};

use crate::cursor::{normalize_ts, Cursor};
use crate::{
    boolean, datetime, fields, http, identity, number, opt_str, parse_time, string, truncate_title,
    web_url, MAX_DESCRIPTION, MAX_TEXT,
};

fn item(repo: &str, body: &Value) -> Item {
    let updated = opt_str(body, "updated_at");
    let id = identity(repo);
    Item {
        id: id.clone(),
        // The title is the name as the user wrote it.
        title: truncate_title(repo),
        url: web_url(body),
        updated_at: updated.and_then(parse_time),
        version: updated.and_then(normalize_ts),
        fields: fields([
            ("repository", Some(json!(id))),
            ("description", string(body, "description", MAX_DESCRIPTION)),
            ("private", boolean(body, "private")),
            ("archived", boolean(body, "archived")),
            ("default_branch", string(body, "default_branch", MAX_TEXT)),
            ("open_issues", number(body, "open_issues_count")),
            ("stars", number(body, "stargazers_count")),
            ("pushed_at", datetime(body, "pushed_at")),
        ]),
    }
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
    Ok(SyncPage {
        upserts,
        deletes: Vec::new(),
        next_cursor: Some(cursor.encode()?),
        done,
        // Every configured repository was seen since the listing began, which
        // is at the first one: the cursor only moves forward from there.
        snapshot_complete: done,
    })
}
