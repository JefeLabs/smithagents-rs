//! `create_issue`: the plan of a new issue in one of the listed repositories.
//!
//! Nothing is read: the plan holds one `POST` of the issue, which the daemon
//! sends once the owner has approved it. The title and the labels are typed
//! by the owner and written only by the JSON encoder; the plan says both as
//! details, quoted, since a long description can push them out of what the
//! owner sees before approving.

use serde_json::{Map, Value};
use smithagents_plugin_sdk::{
    ActionOutcome, ActionPlan, ActionRequest, HttpMethod, HttpResponse, PluginError,
};

use super::{
    accepted, link, message_and_errors, no_input, number, quoted, refused, repository_of,
    NO_REPOSITORY_ID, OPENED_AS,
};
use crate::{http, opt_str, truncate_title};

/// The plan of one run of `create_issue`: one `POST` of `title`, `body` (empty
/// when absent) and, when there are some, `labels`.
pub(super) fn plan(req: &ActionRequest) -> Result<ActionPlan, PluginError> {
    if req.resource.as_deref() != Some("issue") {
        return Err(refused("the action does not apply to that resource"));
    }
    let id = opt_str(&req.inputs, "repository").ok_or_else(|| no_input("repository"))?;
    let (owner, name) = repository_of(id).ok_or_else(|| refused(NO_REPOSITORY_ID))?;
    let title = opt_str(&req.inputs, "title").ok_or_else(|| no_input("title"))?;
    let labels: Vec<&str> = req
        .inputs
        .get("labels")
        .and_then(Value::as_array)
        .map(|labels| labels.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut members = Map::new();
    members.insert("title".into(), title.into());
    members.insert(
        "body".into(),
        opt_str(&req.inputs, "body").unwrap_or("").into(),
    );
    // The title is a detail too: the sent members are sorted, so it can fall past
    // a long description, out of the part of the request the sheet shows.
    let mut details = vec![
        OPENED_AS.to_owned(),
        truncate_title(&format!("Titled {}.", quoted(title))),
    ];
    if !labels.is_empty() {
        members.insert("labels".into(), labels.clone().into());
        // The count first and each label quoted, so a cut or a label holding ", "
        // or a hidden character cannot hide or add a label.
        let shown: Vec<String> = labels.iter().map(|l| quoted(l)).collect();
        details.push(truncate_title(&format!(
            "Labelled ({}): {}.",
            labels.len(),
            shown.join(", ")
        )));
    }
    let url = format!("{}repos/{owner}/{name}/issues", http::API_PREFIX);
    Ok(ActionPlan::new(
        format!("Open an issue in {owner}/{name}: {}", truncate_title(title)),
        vec![http::write(HttpMethod::Post, url, &Value::Object(members))],
    )
    .with_details(details))
}

/// What came of the run from GitHub's answer to the `POST`: a refusal or
/// failure as the writes' mapping makes it, with GitHub's reason read from its
/// `message` and the first of its `errors`; done on any 2xx, since GitHub
/// accepted the write. A 200 or 201 names the issue and links it; any other
/// 2xx says only that GitHub accepted the request.
pub(super) fn complete(answer: &HttpResponse) -> Result<ActionOutcome, PluginError> {
    accepted(answer, message_and_errors)?;
    let sync = vec!["issue".to_owned()];
    Ok(match answer.status {
        200 | 201 => ActionOutcome::new(match number(&answer.body) {
            Some(n) => format!("Opened issue #{n}"),
            None => "Opened an issue".to_owned(),
        })
        .with_url(link(&answer.body)),
        status => ActionOutcome::new(format!(
            "GitHub accepted the request to open an issue (status {status})"
        )),
    }
    .with_sync(sync))
}
