//! The plugin's two actions, `comment` and `set_state`, against `Scripted`,
//! which answers only the addresses a test gives it and panics on any
//! other: no request leaves the test. Every plan's requests are on
//! `https://api.github.com`, built from the record's checked repository and
//! number; a body is written by the JSON encoder; and what GitHub answers
//! becomes an outcome or a reason, and nothing more.

mod common;
use common::*;
use serde_json::{json, Value};
use smithagents_plugin_github::GitHub;
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, Auth, Effect, HttpMethod, HttpRequest, HttpResponse,
    Item, Manifest, Plugin, PluginError, Scope,
};

const ISSUE_7: &str = "https://api.github.com/repos/octo-org/widgets/issues/7";
/// The sentence of a record the plugin cannot address.
const NO_REPOSITORY: &str = "this record names no repository or number";

/// A record of `resource` as the daemon stores it: its `repository` and
/// `number` as the plugin's sync writes them.
fn record(resource: &str, repository: Value, number: Value) -> Item {
    Item {
        id: "github.com/octo-org/widgets#7".into(),
        title: "Widget does not spin".into(),
        url: Some("https://github.com/octo-org/widgets/issues/7".into()),
        updated_at: None,
        version: None,
        fields: json!({
            "repository": repository,
            "number": number,
            "reference": "#7",
            "status": "open",
            "body": format!("a {resource}"),
        }),
    }
}

/// Issue or pull request `n` of `octo-org/widgets`.
fn numbered(resource: &str, n: u64) -> Item {
    record(resource, json!("github.com/octo-org/widgets"), json!(n))
}

fn action(name: &str, resource: &str, target: Item, inputs: Value) -> ActionRequest {
    ActionRequest {
        action: name.into(),
        resource: Some(resource.into()),
        target: Some(target),
        inputs,
        settings: settings(&["octo-org/widgets"]),
    }
}

/// `comment` on record `n` of `resource`, saying `body`.
fn comment_on(resource: &str, n: u64, body: &str) -> ActionRequest {
    action(
        "comment",
        resource,
        numbered(resource, n),
        json!({ "body": body }),
    )
}

/// `set_state` of issue `n` to `state`.
fn set_state_of(n: u64, state: &str) -> ActionRequest {
    action(
        "set_state",
        "issue",
        numbered("issue", n),
        json!({ "state": state }),
    )
}

/// The value of the header `name` of `req`.
fn header<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
    req.headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// A write: the plugin's three headers, `Content-Type: application/json`,
/// the `token` named by key, nothing else.
fn assert_write(req: &HttpRequest) {
    assert_eq!(header(req, "Accept"), Some("application/vnd.github+json"));
    assert_eq!(header(req, "X-GitHub-Api-Version"), Some("2022-11-28"));
    assert_eq!(header(req, "User-Agent"), Some("smithagents"));
    assert_eq!(header(req, "Content-Type"), Some("application/json"));
    assert_eq!(req.headers.len(), 4, "{:?}", req.headers);
    assert_eq!(
        req.auth,
        Some(Auth::Bearer {
            secret: "token".into()
        })
    );
}

/// The plan, checked against the contract, every request on GitHub's API.
fn plan(host: &Scripted, req: ActionRequest) -> Result<ActionPlan, PluginError> {
    let plan = GitHub.plan_action(host, req)?;
    plan.validate().expect("the plan breaks the contract");
    for r in &plan.requests {
        assert!(
            r.url
                .starts_with("https://api.github.com/repos/octo-org/widgets/issues/"),
            "{}",
            r.url
        );
    }
    Ok(plan)
}

fn body_of(req: &HttpRequest) -> Value {
    serde_json::from_slice(req.body.as_deref().unwrap()).unwrap()
}

fn refused(message: &str) -> PluginError {
    PluginError::Refused {
        message: message.into(),
    }
}

#[test]
fn the_manifest_declares_the_two_actions_under_contract_2() {
    let m = Manifest::parse(include_str!("../plugin.toml")).unwrap();
    assert_eq!(m.contract, 2);
    assert_eq!(
        m.actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["comment", "set_state"]
    );
    let comment = m.action("comment").unwrap();
    assert_eq!(
        (comment.label.as_str(), comment.effect),
        ("Comment", Effect::Remote)
    );
    let applies = comment.applies_to.as_ref().unwrap();
    assert_eq!(
        (applies.resources.as_slice(), applies.scope),
        (
            &["issue".to_owned(), "pull_request".to_owned()][..],
            Scope::Row
        )
    );
    assert!(comment.command.is_none(), "fulfilled by the plugin's code");
    assert_eq!(
        comment.check_inputs(&json!({"body": "Looks right.\nShip it."})),
        Ok(json!({"body": "Looks right.\nShip it."}))
    );
    let set_state = m.action("set_state").unwrap();
    assert_eq!(
        (set_state.label.as_str(), set_state.effect),
        ("Close or reopen", Effect::Remote)
    );
    let applies = set_state.applies_to.as_ref().unwrap();
    assert_eq!(
        (applies.resources.as_slice(), applies.scope),
        (&["issue".to_owned()][..], Scope::Row)
    );
    for state in ["open", "completed", "not_planned"] {
        assert!(set_state.check_inputs(&json!({ "state": state })).is_ok());
    }
    assert!(set_state
        .check_inputs(&json!({ "state": "duplicate" }))
        .is_err());

    // Under contract 1 the same declarations refuse the manifest: an action
    // the plugin's code fulfils needs contract 2. (A daemon that knows only
    // contract 1 refuses this manifest sooner, for its contract.)
    let source = include_str!("../plugin.toml");
    assert_eq!(source.matches("contract = 2\n").count(), 1);
    let refused = Manifest::parse(&source.replace("contract = 2\n", "contract = 1\n"));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "action \"comment\" is fulfilled by the plugin's code, which needs contract 2"
    );
}

#[test]
fn a_comment_is_one_post_of_its_body() {
    for (resource, n) in [("issue", 7), ("pull_request", 8)] {
        let host = Scripted::new();
        let plan = plan(&host, comment_on(resource, n, "Looks right.\nShip it.")).unwrap();
        assert_eq!(plan.summary, format!("Comment on #{n} in octo-org/widgets"));
        assert_eq!(
            plan.details,
            ["Posted as the account of the GitHub sign-in."]
        );
        assert_eq!(plan.source_version, None);
        assert_eq!(plan.requests.len(), 1);
        let r = &plan.requests[0];
        assert_eq!(
            (r.method, r.url.as_str()),
            (
                HttpMethod::Post,
                format!("https://api.github.com/repos/octo-org/widgets/issues/{n}/comments")
                    .as_str()
            )
        );
        assert_eq!(body_of(r), json!({"body": "Looks right.\nShip it."}));
        assert_write(r);
        assert!(host.requests().is_empty(), "a comment reads nothing first");
    }
}

#[test]
fn a_comments_body_is_written_by_the_json_encoder() {
    let mut text = String::from(
        "He said \"ship it\", then \\ and \\\" and a tab\there.\nSecond line\r\n</script><script>alert(1)</script>\u{2028}é\u{1d11e}",
    );
    while text.len() < 60 * 1024 {
        text.push_str(" and more");
    }
    let host = Scripted::new();
    let plan = plan(&host, comment_on("issue", 7, &text)).unwrap();
    let sent = plan.requests[0].body.as_deref().unwrap();
    // Byte for byte what the encoder writes of the input, and read back,
    // the input itself.
    assert_eq!(sent, serde_json::to_vec(&json!({ "body": text })).unwrap());
    assert_eq!(body_of(&plan.requests[0])["body"], json!(text));
    assert!(sent.len() > 60 * 1024);
}

#[test]
fn a_record_that_names_no_usable_repository_or_number_is_refused_with_nothing_planned() {
    let repositories = [
        json!("evil.example/octo-org/widgets"),
        json!("github.com.evil.example/octo-org/widgets"),
        json!("github.com@evil.example/octo-org/widgets"),
        json!("github.com/octo-org@evil.example/widgets"),
        json!("github.com/octo-org/widgets@evil.example"),
        json!("https://github.com/octo-org/widgets"),
        json!("//evil.example/octo-org/widgets"),
        json!("octo-org/widgets"),
        json!("GITHUB.COM/octo-org/widgets"),
        json!("github.com/octo-org/../../evil"),
        json!("github.com/../widgets"),
        json!("github.com/octo-org/.."),
        json!("github.com/octo-org/widgets/extra"),
        json!("github.com/octo-org/widgets/"),
        json!("github.com//widgets"),
        json!("github.com/octo-org/"),
        json!("github.com/octo-org"),
        json!("github.com/octo-org/widgets?per_page=1"),
        json!("github.com/octo-org/widgets#1"),
        json!("github.com/octo-org/wid gets"),
        json!("github.com/octo-org/wid%2Fgets"),
        json!("github.com/octo-org/widgets\n"),
        json!("github.com/octo-org/wídgets"),
        json!(format!("github.com/{}/widgets", "o".repeat(40))),
        json!(format!("github.com/octo-org/{}", "w".repeat(101))),
        json!(""),
        json!(null),
        json!(["github.com/octo-org/widgets"]),
        json!({"id": "github.com/octo-org/widgets"}),
    ];
    let numbers = [
        json!(0),
        json!(-7),
        json!(7.5),
        json!(7.0),
        json!("7"),
        json!("7/../../evil"),
        json!(null),
        json!([7]),
    ];
    let mut cases: Vec<Item> = repositories
        .iter()
        .map(|repo| record("issue", repo.clone(), json!(7)))
        .chain(
            numbers
                .iter()
                .map(|n| record("issue", json!("github.com/octo-org/widgets"), n.clone())),
        )
        .collect();
    let mut no_fields = numbered("issue", 7);
    no_fields.fields = json!({});
    cases.push(no_fields);
    let mut not_an_object = numbered("issue", 7);
    not_an_object.fields = json!("github.com/octo-org/widgets#7");
    cases.push(not_an_object);

    for target in cases {
        let fields = target.fields.clone();
        for req in [
            action(
                "comment",
                "issue",
                target.clone(),
                json!({"body": "Looks right."}),
            ),
            action(
                "set_state",
                "issue",
                target.clone(),
                json!({"state": "completed"}),
            ),
        ] {
            // `Scripted` knows no address: a request would panic.
            let host = Scripted::new();
            assert_eq!(
                GitHub.plan_action(&host, req.clone()),
                Err(refused(NO_REPOSITORY)),
                "{} {fields}",
                req.action
            );
            assert!(host.requests().is_empty());
        }
    }
    // And a run with no record at all.
    let mut none = comment_on("issue", 7, "Looks right.");
    none.target = None;
    assert_eq!(
        GitHub.plan_action(&Scripted::new(), none),
        Err(refused(NO_REPOSITORY))
    );
}

#[test]
fn the_highest_number_and_the_longest_names_github_allows_are_addressed() {
    let owner = "o".repeat(39);
    let name = format!("w.{}-_", "x".repeat(96));
    let target = record(
        "issue",
        json!(format!("github.com/{owner}/{name}")),
        json!(u64::MAX),
    );
    let plan = GitHub
        .plan_action(
            &Scripted::new(),
            action("comment", "issue", target, json!({"body": "Hi."})),
        )
        .unwrap();
    assert_eq!(
        plan.requests[0].url,
        format!(
            "https://api.github.com/repos/{owner}/{name}/issues/{}/comments",
            u64::MAX
        )
    );
    assert_eq!(
        plan.summary,
        format!("Comment on #{} in {owner}/{name}", u64::MAX)
    );
}

/// `Scripted` answering the issue's `GET` with `entry`.
fn issue_answering(entry: Value) -> Scripted {
    Scripted::new().ok_json(ISSUE_7, &entry)
}

#[test]
fn closing_reads_the_issue_first_and_names_its_state() {
    let host = issue_answering(json!({"number": 7, "state": "open", "state_reason": null}));
    let plan = plan(&host, set_state_of(7, "not_planned")).unwrap();
    assert_eq!(plan.summary, "Close #7 in octo-org/widgets as not planned");
    assert_eq!(plan.details, ["#7 is open now."]);
    assert_eq!(plan.source_version.as_deref(), Some("open"));
    assert_eq!(plan.requests.len(), 1);
    let r = &plan.requests[0];
    assert_eq!((r.method, r.url.as_str()), (HttpMethod::Patch, ISSUE_7));
    assert_eq!(
        body_of(r),
        json!({"state": "closed", "state_reason": "not_planned"})
    );
    assert_write(r);
    // The one read, a GET of the issue with the plugin's headers.
    let seen = host.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].url, ISSUE_7);
    assert_standard(&seen[0]);

    let completed = plan_of(json!({"state": "open"}), "completed").unwrap();
    assert_eq!(
        completed.summary,
        "Close #7 in octo-org/widgets as completed"
    );
    assert_eq!(
        body_of(&completed.requests[0]),
        json!({"state": "closed", "state_reason": "completed"})
    );

    // `source_version` from `state` and `state_reason`, and the one
    // detail that says the state read in words: what a conflict's new plan
    // shows of what changed. Only the reasons the plugin knows are named;
    // any other, which is GitHub's text, reads `closed`.
    for (entry, version, detail) in [
        (
            json!({"state": "open", "state_reason": "reopened"}),
            "open",
            "#7 is open now.",
        ),
        (
            json!({"state": "closed", "state_reason": null}),
            "closed",
            "#7 is closed now.",
        ),
        (json!({"state": "closed"}), "closed", "#7 is closed now."),
        (
            json!({"state": "closed", "state_reason": "duplicate"}),
            "closed:duplicate",
            "#7 is closed now.",
        ),
        (
            json!({"state": "closed", "state_reason": "<b>\u{202e}now"}),
            "closed:<b>\u{202e}now",
            "#7 is closed now.",
        ),
        (
            json!({"state": "closed", "state_reason": "completed"}),
            "closed:completed",
            "#7 is closed as completed now.",
        ),
    ] {
        let plan = plan_of(entry.clone(), "not_planned").unwrap();
        assert_eq!(plan.source_version.as_deref(), Some(version), "{entry}");
        assert_eq!(plan.details, [detail], "{entry}");
    }
    let reopened = plan_of(
        json!({"state": "closed", "state_reason": "not_planned"}),
        "open",
    )
    .unwrap();
    assert_eq!(reopened.details, ["#7 is closed as not planned now."]);
    let closed = plan_of(
        json!({"state": "closed", "state_reason": "completed"}),
        "not_planned",
    )
    .unwrap();
    assert_eq!(
        body_of(&closed.requests[0]),
        json!({"state": "closed", "state_reason": "not_planned"}),
        "a reason changed is a close again"
    );

    // Already as asked, or a pull request: refused, nothing planned.
    assert_eq!(
        plan_of(
            json!({"state": "closed", "state_reason": "not_planned"}),
            "not_planned"
        ),
        Err(refused("#7 is already closed as not planned"))
    );
    assert_eq!(
        plan_of(
            json!({"state": "closed", "state_reason": "completed"}),
            "completed"
        ),
        Err(refused("#7 is already closed as completed"))
    );
    assert_eq!(
        plan_of(
            json!({"state": "open", "pull_request": {"url": "x"}}),
            "completed"
        ),
        Err(refused("#7 is a pull request"))
    );
    assert_eq!(
        plan_of(json!({"state": "open", "pull_request": null}), "completed"),
        Err(refused("#7 is a pull request"))
    );
}

/// The plan of `set_state` to `state` while the issue's `GET` answers
/// `entry`.
fn plan_of(entry: Value, state: &str) -> Result<ActionPlan, PluginError> {
    plan(&issue_answering(entry), set_state_of(7, state))
}

#[test]
fn reopening_is_one_patch_and_an_open_issue_is_refused() {
    let plan = plan_of(
        json!({"state": "closed", "state_reason": "not_planned"}),
        "open",
    )
    .unwrap();
    assert_eq!(plan.summary, "Reopen #7 in octo-org/widgets");
    assert_eq!(plan.source_version.as_deref(), Some("closed:not_planned"));
    assert_eq!(body_of(&plan.requests[0]), json!({"state": "open"}));
    assert_eq!(plan.requests[0].method, HttpMethod::Patch);
    for entry in [
        json!({"state": "open"}),
        json!({"state": "open", "state_reason": "reopened"}),
    ] {
        assert_eq!(plan_of(entry, "open"), Err(refused("#7 is already open")));
    }
}

#[test]
fn an_answer_to_the_read_that_is_not_an_issue_plans_nothing() {
    for entry in [
        json!([]),
        json!("open"),
        json!({}),
        json!({"state": "locked"}),
        json!({"state": 1}),
    ] {
        let got = plan_of(entry.clone(), "completed");
        assert!(
            matches!(got, Err(PluginError::Other { .. })),
            "{entry}: {got:?}"
        );
    }
    // The read's own refusals, as a sync's.
    let host = Scripted::new().on(ISSUE_7, 401, &[], b"{}".to_vec());
    assert_eq!(
        GitHub.plan_action(&host, set_state_of(7, "completed")),
        Err(PluginError::Auth {
            message: "GitHub rejected the token".into()
        })
    );
    let host = Scripted::new().on(ISSUE_7, 404, &[], b"{}".to_vec());
    assert!(matches!(
        GitHub.plan_action(&host, set_state_of(7, "completed")),
        Err(PluginError::Settings { .. })
    ));
    // An issue that moved, or whose repository was transferred: the host
    // follows no redirect, and nothing is planned for another address.
    let moved = [("Location", "https://api.github.com/repositories/1/issues/7")];
    let host = Scripted::new().on(ISSUE_7, 301, &moved, b"{}".to_vec());
    let got = GitHub.plan_action(&host, set_state_of(7, "completed"));
    assert!(
        matches!(&got, Err(PluginError::Settings { message }) if message.contains("moved")),
        "{got:?}"
    );
    assert_eq!(host.requests().len(), 1, "the redirect was not followed");
}

/// What the plugin makes of `status` and `body` as the answer to `req`'s
/// one request.
fn completed(req: ActionRequest, status: u16, body: &[u8]) -> Result<ActionOutcome, PluginError> {
    let plan = match req.action.as_str() {
        "set_state" => plan_of(json!({"state": "open"}), "completed").unwrap(),
        _ => GitHub.plan_action(&Scripted::new(), req.clone()).unwrap(),
    };
    let answer = HttpResponse {
        status,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: body.to_vec(),
    };
    // Completing reads nothing: `Scripted` knows no address.
    GitHub.complete_action(&Scripted::new(), req, plan, vec![answer])
}

fn comment_answered(status: u16, body: &Value) -> Result<ActionOutcome, PluginError> {
    completed(
        comment_on("issue", 7, "Looks right."),
        status,
        &serde_json::to_vec(body).unwrap(),
    )
}

#[test]
fn githubs_answer_becomes_the_outcome_or_the_reason() {
    let link = "https://github.com/octo-org/widgets/issues/7#issuecomment-1";
    assert_eq!(
        comment_answered(
            201,
            &json!({"id": 1, "html_url": link, "body": "Looks right."})
        ),
        Ok(ActionOutcome {
            message: "Commented on #7".into(),
            url: Some(link.into()),
            sync: vec!["issue".into()],
        })
    );
    // On a pull request, its own resource is synced.
    let on_pull = completed(
        comment_on("pull_request", 8, "Looks right."),
        201,
        &serde_json::to_vec(&json!({
            "html_url": "https://github.com/octo-org/widgets/pull/8#issuecomment-2"
        }))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        (on_pull.message.as_str(), on_pull.sync.as_slice()),
        ("Commented on #8", &["pull_request".to_owned()][..])
    );
    // A close or a reopen, answered 200 with the issue.
    let issue = serde_json::to_vec(&json!({
        "html_url": "https://github.com/octo-org/widgets/issues/7", "state": "closed"
    }))
    .unwrap();
    for (state, message) in [
        ("completed", "Closed #7 as completed"),
        ("not_planned", "Closed #7 as not planned"),
        ("open", "Reopened #7"),
    ] {
        assert_eq!(
            completed(set_state_of(7, state), 200, &issue),
            Ok(ActionOutcome {
                message: message.into(),
                url: Some("https://github.com/octo-org/widgets/issues/7".into()),
                sync: vec!["issue".into()],
            })
        );
    }

    assert_eq!(
        comment_answered(401, &json!({"message": "Bad credentials"})),
        Err(PluginError::Auth {
            message: "GitHub rejected the token".into()
        })
    );
    for status in [403, 404, 410, 422] {
        assert_eq!(
            comment_answered(status, &json!({"message": "Resource not accessible"})),
            Err(refused("GitHub refused: Resource not accessible")),
            "{status}"
        );
    }
    for status in [409, 412] {
        assert_eq!(
            comment_answered(status, &json!({"message": "Conflict"})),
            Err(PluginError::Conflict {
                message: format!("GitHub returned status {status}")
            }),
            "{status}"
        );
    }
    for status in [400, 429, 500, 502] {
        assert_eq!(
            comment_answered(status, &json!({"message": "Something"})),
            Err(PluginError::Http {
                message: format!("GitHub returned status {status}")
            }),
            "{status}"
        );
    }
}

/// Once GitHub answered 2xx it accepted the write. A 2xx the plugin does
/// not expect is an outcome, never an error: a run that read `failed`
/// would invite a second comment. Nothing of such an answer is read.
#[test]
fn any_other_2xx_is_an_accepted_request_not_a_failure() {
    let link = "https://github.com/octo-org/widgets/issues/7#issuecomment-1";
    for status in [202, 203, 204, 205, 206, 299] {
        assert_eq!(
            comment_answered(status, &json!({"html_url": link, "message": "Queued"})),
            Ok(ActionOutcome {
                message: format!("GitHub accepted the request for #7 (status {status})"),
                url: None,
                sync: vec!["issue".into()],
            }),
            "{status}"
        );
    }
    assert_eq!(
        completed(set_state_of(7, "completed"), 202, b""),
        Ok(ActionOutcome {
            message: "GitHub accepted the request for #7 (status 202)".into(),
            url: None,
            sync: vec!["issue".into()],
        })
    );
    let on_pull = completed(comment_on("pull_request", 8, "Looks right."), 204, b"");
    assert_eq!(
        on_pull,
        Ok(ActionOutcome {
            message: "GitHub accepted the request for #8 (status 204)".into(),
            url: None,
            sync: vec!["pull_request".into()],
        })
    );
}

#[test]
fn only_a_string_message_of_an_object_is_read_and_cut_at_200_characters() {
    let long = "é".repeat(250);
    assert_eq!(
        comment_answered(422, &json!({"message": long})),
        Err(refused(&format!("GitHub refused: {}", "é".repeat(200))))
    );
    // No message to read: the status says it, and nothing else of the
    // answer is copied.
    for body in [
        json!({"errors": [{"message": "hidden"}]}),
        json!({"message": {"text": "hidden"}}),
        json!({"message": ["hidden"]}),
        json!({"message": 7}),
        json!({"message": ""}),
        json!({"message": "   "}),
        // Only characters that draw nothing: no message either.
        json!({"message": "\u{200b}\u{200b}"}),
        json!({"message": " \u{202e}\u{feff}\n\u{200d} "}),
        json!(["message", "hidden"]),
        json!("hidden"),
    ] {
        assert_eq!(
            comment_answered(422, &body),
            Err(refused("GitHub returned status 422")),
            "{body}"
        );
    }
    assert_eq!(
        completed(comment_on("issue", 7, "Hi."), 403, b"hidden, not JSON"),
        Err(refused("GitHub returned status 403"))
    );
}

#[test]
fn an_outcomes_link_is_kept_only_on_github_over_https() {
    for kept in [
        "https://github.com/octo-org/widgets/issues/7#issuecomment-1",
        "https://github.com/octo-org/widgets/issues/7",
    ] {
        let outcome = comment_answered(201, &json!({ "html_url": kept })).unwrap();
        assert_eq!(outcome.url.as_deref(), Some(kept));
    }
    for dropped in [
        json!("http://github.com/octo-org/widgets/issues/7"),
        json!("https://evil.example/octo-org/widgets/issues/7"),
        json!("https://github.com.evil.example/octo-org/widgets/issues/7"),
        json!("https://evil.example.github.com/octo-org/widgets/issues/7"),
        json!("https://github.com@evil.example/octo-org/widgets/issues/7"),
        json!("https://user:pass@github.com/octo-org/widgets/issues/7"),
        json!("https://github.com:8443/octo-org/widgets/issues/7"),
        json!("https://api.github.com/repos/octo-org/widgets/issues/7"),
        json!("javascript:alert(1)"),
        json!("https://github.com/octo-org/widgets/issues/7 and more"),
        json!(format!("https://github.com/{}", "a".repeat(5000))),
        json!("not a url"),
        json!(""),
        json!(7),
        json!(null),
        json!({"href": "https://github.com/octo-org/widgets/issues/7"}),
    ] {
        let outcome = comment_answered(201, &json!({ "html_url": dropped })).unwrap();
        assert_eq!(
            (outcome.message.as_str(), outcome.url),
            ("Commented on #7", None),
            "{dropped}"
        );
    }
    // An answer that is no object, or no JSON, still says it was done.
    for body in [b"[]".as_slice(), b"", b"not JSON"] {
        let outcome = completed(comment_on("issue", 7, "Hi."), 201, body).unwrap();
        assert_eq!(
            (outcome.message.as_str(), outcome.url),
            ("Commented on #7", None)
        );
    }
}
