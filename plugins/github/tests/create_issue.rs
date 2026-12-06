//! `create_issue` against `Scripted`: it reads nothing, plans one POST, and
//! makes an outcome of GitHub's answer as `open_pull_request` does.

mod common;
use common::*;
use serde_json::{json, Value};
use smithagents_plugin_github::GitHub;
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, Effect, FieldType, HttpMethod, HttpResponse,
    InputError, Manifest, Plugin, PluginError, Scope,
};

const ISSUES: &str = "https://api.github.com/repos/octo/alpha/issues";
const OPENED_AS: &str = "Opened as the account of the GitHub sign-in.";
/// The detail of `issue_inputs()`'s title.
const TITLED: &str = "Titled \"Parser crashes on an empty file\".";

/// `create_issue` on the resource `issue`, with `inputs`; no target.
fn new_issue(inputs: Value) -> ActionRequest {
    ActionRequest::new("create_issue", inputs, settings(&["octo/alpha"]))
        .with_resource(Some("issue".into()))
}

/// repository "github.com/octo/alpha", title "Parser crashes on an empty file",
/// body "Open an empty file.\nThe parser stops.", labels ["bug", "parser"].
fn issue_inputs() -> Value {
    json!({
        "repository": "github.com/octo/alpha",
        "title": "Parser crashes on an empty file",
        "body": "Open an empty file.\nThe parser stops.",
        "labels": ["bug", "parser"],
    })
}

/// `issue_inputs()` with `key` set to `value`.
fn with(key: &str, value: Value) -> Value {
    let mut inputs = issue_inputs();
    inputs[key] = value;
    inputs
}

/// `issue_inputs()` without `key`.
fn without(key: &str) -> Value {
    let mut inputs = issue_inputs();
    if let Some(object) = inputs.as_object_mut() {
        object.remove(key);
    }
    inputs
}

/// The plan of `inputs`, which must be one that checks against the contract.
fn planned(inputs: Value) -> ActionPlan {
    let plan = GitHub
        .plan_action(&Scripted::new(), new_issue(inputs))
        .unwrap_or_else(|e| panic!("the plan: {e:?}"));
    plan.validate()
        .unwrap_or_else(|e| panic!("the plan breaks the contract: {e:?}"));
    plan
}

fn missing(key: &str) -> PluginError {
    PluginError::Other {
        message: format!("input {key:?} is missing"),
    }
}

/// What the plugin makes of GitHub answering `status` with `body` to the
/// planned POST, planned from `issue_inputs()`.
fn answered(status: u16, body: &[u8]) -> Result<ActionOutcome, PluginError> {
    let plan = planned(issue_inputs());
    let answer = HttpResponse::new(
        status,
        vec![("Content-Type".to_owned(), "application/json".to_owned())],
        body.to_vec(),
    );
    GitHub.complete_action(
        &Scripted::new(),
        new_issue(issue_inputs()),
        plan,
        vec![answer],
    )
}

/// `answered` with `body` written as JSON.
fn answered_json(status: u16, body: &Value) -> Result<ActionOutcome, PluginError> {
    answered(
        status,
        &serde_json::to_vec(body).unwrap_or_else(|e| panic!("{e}")),
    )
}

/// The outcome of an issue opened, with `message` and the link GitHub gave.
fn opened(message: &str, url: Option<&str>) -> Result<ActionOutcome, PluginError> {
    Ok(ActionOutcome::new(message)
        .with_url(url.map(str::to_owned))
        .with_sync(vec!["issue".into()]))
}

#[test]
fn an_issue_is_one_post_of_its_inputs_and_reads_nothing() {
    let host = Scripted::new();
    let plan = GitHub
        .plan_action(&host, new_issue(issue_inputs()))
        .unwrap_or_else(|e| panic!("the plan: {e:?}"));
    plan.validate()
        .unwrap_or_else(|e| panic!("the plan breaks the contract: {e:?}"));
    assert_eq!(
        plan.summary,
        "Open an issue in octo/alpha: Parser crashes on an empty file"
    );
    assert_eq!(
        plan.details,
        [OPENED_AS, TITLED, "Labelled (2): \"bug\", \"parser\"."]
    );
    assert_eq!(plan.source_version, None);
    assert_eq!(plan.requests.len(), 1);
    let r = &plan.requests[0];
    assert_eq!((r.method, r.url.as_str()), (HttpMethod::Post, ISSUES));
    assert_write(r);
    assert_eq!(
        r.body.as_deref(),
        Some(
            serde_json::to_vec(&json!({
                "title": "Parser crashes on an empty file",
                "body": "Open an empty file.\nThe parser stops.",
                "labels": ["bug", "parser"],
            }))
            .unwrap_or_else(|e| panic!("{e}"))
            .as_slice()
        )
    );
    assert!(host.requests().is_empty());
}

#[test]
fn labels_are_said_in_the_inputs_order_and_left_out_when_there_are_none() {
    let plan = planned(with("labels", json!(["parser", "bug"])));
    assert_eq!(
        plan.details,
        [OPENED_AS, TITLED, "Labelled (2): \"parser\", \"bug\"."]
    );
    assert_eq!(
        body_of(&plan.requests[0])["labels"],
        json!(["parser", "bug"])
    );
    // A label holding ", " or a control character cannot pass for two, or hide.
    let plan = planned(with("labels", json!(["a, b", "c\nd"])));
    assert_eq!(
        plan.details,
        [OPENED_AS, TITLED, "Labelled (2): \"a, b\", \"c\\nd\"."]
    );
    assert_eq!(
        body_of(&plan.requests[0])["labels"],
        json!(["a, b", "c\nd"])
    );
    // No labels: no member, and the one detail.
    for inputs in [with("labels", json!([])), without("labels")] {
        let plan = planned(inputs);
        assert_eq!(plan.details, [OPENED_AS, TITLED]);
        assert_eq!(body_of(&plan.requests[0]).get("labels"), None);
    }
    // No description: an empty body.
    for inputs in [without("body"), with("body", Value::Null)] {
        let plan = planned(inputs);
        assert_eq!(body_of(&plan.requests[0])["body"], json!(""));
    }
}

#[test]
fn a_label_that_is_not_a_string_is_skipped() {
    let plan = planned(with("labels", json!(["bug", 7, null, "parser"])));
    assert_eq!(
        plan.details,
        [OPENED_AS, TITLED, "Labelled (2): \"bug\", \"parser\"."]
    );
    assert_eq!(
        body_of(&plan.requests[0])["labels"],
        json!(["bug", "parser"])
    );
    // Only such entries: no labels at all.
    let plan = planned(with("labels", json!([7, null])));
    assert_eq!(plan.details, [OPENED_AS, TITLED]);
    assert_eq!(body_of(&plan.requests[0]).get("labels"), None);
}

#[test]
fn the_manifest_declares_create_issue_as_the_design_writes_it() {
    let source = include_str!("../plugin.toml");
    let strict = Manifest::parse_strict(source).unwrap();
    assert_eq!(strict.notes(), &[]);
    let a = strict.action("create_issue").unwrap();
    assert_eq!(
        (a.label.as_str(), a.effect, a.command.is_none()),
        ("New issue", Effect::Remote, true)
    );
    let to = a.applies_to.as_ref().unwrap();
    assert_eq!(
        (to.resources.as_slice(), to.scope),
        (&["issue".to_owned()][..], Scope::Resource)
    );
    let shape: Vec<_> = a
        .inputs
        .iter()
        .map(|i| {
            (
                i.key.as_str(),
                i.label.as_str(),
                i.ty,
                i.required,
                i.multiline,
                i.options_from.as_ref().map(|o| o.resource.as_str()),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            (
                "repository",
                "Repository",
                FieldType::Text,
                true,
                false,
                Some("repository")
            ),
            ("title", "Title", FieldType::Text, true, false, None),
            ("body", "Description", FieldType::Text, false, true, None),
            ("labels", "Labels", FieldType::Tags, false, false, None),
        ]
    );
    assert!(a
        .check_inputs(
            &json!({"repository": "github.com/octo/alpha", "title": "T", "labels": ["bug"]})
        )
        .is_ok());
    assert_eq!(
        a.check_inputs(&json!({"repository": "github.com/octo/alpha"})),
        Err(InputError::Missing("title".into()))
    );
}

#[test]
fn a_long_title_is_cut_in_the_summary_and_sent_whole() {
    let title = "t".repeat(65_536);
    let plan = planned(with("title", json!(title)));
    assert_eq!(
        plan.summary,
        format!("Open an issue in octo/alpha: {}", "t".repeat(512))
    );
    // The title is also a detail, cut to 512 characters as the others are.
    assert_eq!(plan.details[1], format!("Titled \"{}", "t".repeat(504)));
    assert_eq!(plan.details[1].chars().count(), 512);
    assert_eq!(body_of(&plan.requests[0])["title"], json!(title));
}

#[test]
fn fifty_long_labels_are_cut_in_their_detail_and_sent_whole() {
    let labels: Vec<String> = (0..50)
        .map(|i| format!("{i:02}-{}", "l".repeat(125)))
        .collect();
    let plan = planned(with("labels", json!(labels)));
    // The whole detail is cut to 512 characters: "Labelled (50): " is 15, each quoted
    // label 130 and each ", " 2, so three labels whole (15 + 3 × 132 = 411) and, of the
    // fourth, its opening quote and 100 characters.
    assert_eq!(
        plan.details[2],
        format!(
            "Labelled (50): {:?}, {:?}, {:?}, \"{}",
            labels[0],
            labels[1],
            labels[2],
            &labels[3][..100]
        )
    );
    assert_eq!(plan.details[2].chars().count(), 512);
    assert_eq!(body_of(&plan.requests[0])["labels"], json!(labels));
}

#[test]
fn a_label_with_a_hidden_character_is_quoted_so_the_detail_holds_none() {
    // A zero-width space and a right-to-left override, as a person could type them.
    let labels = ["a\u{200B}b", "c\u{202E}d"];
    let plan = planned(with("labels", json!(labels)));
    for text in plan.details.iter().chain([&plan.summary]) {
        assert!(
            !text.chars().any(smithagents_plugin_protocol::text::hidden),
            "hidden character in {text:?}"
        );
    }
    // The request carries the labels as typed.
    assert_eq!(body_of(&plan.requests[0])["labels"], json!(labels));
}

/// One character of every range `text::hidden` names.
const HIDDEN: [char; 23] = [
    '\u{00AD}',
    '\u{034F}',
    '\u{061C}',
    '\u{115F}',
    '\u{1160}',
    '\u{17B4}',
    '\u{180B}',
    '\u{200B}',
    '\u{2028}',
    '\u{202E}',
    '\u{2060}',
    '\u{2800}',
    '\u{3164}',
    '\u{FE0F}',
    '\u{FEFF}',
    '\u{FFA0}',
    '\u{FFF0}',
    '\u{13430}',
    '\u{16FE4}',
    '\u{1BCA0}',
    '\u{1D159}',
    '\u{1D173}',
    '\u{E0001}',
];

/// No detail of `plan` holds a hidden character. (The summary keeps the title
/// as typed, as the design says; the daemon shows it as one clean line.)
fn assert_no_hidden(plan: &ActionPlan) {
    for text in &plan.details {
        assert!(
            !text.chars().any(smithagents_plugin_protocol::text::hidden),
            "hidden character in {text:?}"
        );
    }
}

#[test]
fn a_title_past_a_long_description_is_shown_quoted_with_its_hidden_character_escaped() {
    // The title is the last member of the sent request, past what the sheet shows
    // of a long description: its detail is the owner's only sight of it.
    let mut inputs = with("title", json!("Fix parser\u{202E}gnp.exe"));
    inputs["body"] = json!("x".repeat(9_000));
    let plan = planned(inputs);
    assert_no_hidden(&plan);
    assert_eq!(plan.details[1], "Titled \"Fix parser\\u{202e}gnp.exe\".");
    assert_eq!(
        body_of(&plan.requests[0])["title"],
        json!("Fix parser\u{202E}gnp.exe")
    );
}

#[test]
fn every_hidden_character_is_escaped_in_a_title_and_in_a_label() {
    for c in HIDDEN {
        let typed = format!("a{c}b");
        let escaped = format!("a\\u{{{:x}}}b", u32::from(c));
        let plan = planned(with("title", json!(typed)));
        assert_no_hidden(&plan);
        assert_eq!(plan.details[1], format!("Titled \"{escaped}\"."), "{c:?}");
        let plan = planned(with("labels", json!([typed, "ok"])));
        assert_no_hidden(&plan);
        assert_eq!(
            plan.details[2],
            format!("Labelled (2): \"{escaped}\", \"ok\"."),
            "{c:?}"
        );
        assert_eq!(body_of(&plan.requests[0])["labels"], json!([typed, "ok"]));
    }
}

#[test]
fn an_issue_needs_a_repository_and_a_title() {
    for repository in [
        "github.com/octo",
        "octo/alpha",
        "GITHUB.COM/octo/alpha",
        "github.com/octo/alpha#7",
    ] {
        let host = Scripted::new();
        assert_eq!(
            GitHub.plan_action(&host, new_issue(with("repository", json!(repository)))),
            Err(refused("this record names no repository")),
            "{repository}"
        );
        assert!(host.requests().is_empty());
    }
    assert_eq!(
        GitHub.plan_action(&Scripted::new(), new_issue(without("repository"))),
        Err(missing("repository"))
    );
    assert_eq!(
        GitHub.plan_action(&Scripted::new(), new_issue(without("title"))),
        Err(missing("title"))
    );
    let wrong = ActionRequest::new("create_issue", issue_inputs(), settings(&["octo/alpha"]))
        .with_resource(Some("repository".into()));
    assert_eq!(
        GitHub.plan_action(&Scripted::new(), wrong),
        Err(refused("the action does not apply to that resource"))
    );
}

#[test]
fn an_opened_issue_is_done_with_its_number_and_link() {
    let link = "https://github.com/octo/alpha/issues/7";
    for status in [200, 201] {
        assert_eq!(
            answered_json(status, &json!({"number": 7, "html_url": link})),
            opened("Opened issue #7", Some(link))
        );
        // No number: the link stays.
        assert_eq!(
            answered_json(status, &json!({"html_url": link})),
            opened("Opened an issue", Some(link))
        );
        // A link the plugin does not keep is none.
        assert_eq!(
            answered_json(
                status,
                &json!({"number": 7, "html_url": "https://example.com/issues/7"})
            ),
            opened("Opened issue #7", None)
        );
    }
    // Any other 2xx: GitHub accepted the request, and nothing else is read.
    assert_eq!(
        answered_json(202, &json!({"number": 7, "html_url": link})),
        opened(
            "GitHub accepted the request to open an issue (status 202)",
            None
        )
    );
}

#[test]
fn githubs_refusal_of_an_issue_names_its_first_error() {
    let invalid = json!({"message": "Validation Failed", "errors": [{"resource": "Issue",
        "code": "invalid", "field": "title", "message": "title is too long"}]});
    assert_eq!(
        answered_json(422, &invalid),
        Err(refused(
            "GitHub refused: Validation Failed: title is too long"
        ))
    );
    assert_eq!(
        answered_json(404, &json!({"message": "Not Found"})),
        Err(refused("GitHub refused: Not Found"))
    );
    assert_eq!(
        answered_json(403, &json!({})),
        Err(refused("GitHub returned status 403"))
    );
    assert_eq!(
        answered(401, b"{}"),
        Err(PluginError::Auth {
            message: "GitHub rejected the token".into()
        })
    );
    assert_eq!(
        answered(409, b"{}"),
        Err(PluginError::Conflict {
            message: "GitHub returned status 409".into()
        })
    );
    assert_eq!(
        answered(500, b"{}"),
        Err(PluginError::Http {
            message: "GitHub returned status 500".into()
        })
    );
}
