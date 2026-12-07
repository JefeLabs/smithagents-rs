//! `open_pull_request` against `Scripted`: the reads it makes (each a GET on
//! api.github.com with the plugin's headers), the one POST it plans, and every
//! refusal, with nothing read that a refusal makes needless.

mod common;
use common::*;
use serde_json::{json, Value};
use smithagents_plugin_github::GitHub;
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, Effect, FieldType, HttpMethod, HttpRequest,
    HttpResponse, InputError, Item, Manifest, Plugin, PluginError, Scope,
};

const REPO: &str = "https://api.github.com/repos/octo/alpha";
const HEAD: &str = "agent/mercury-1a2b3c4d";
const SHA: &str = "5d4a7e3c9f1b6a8c0e2f4b5d7c9a1e3f6b8d0a2c";
const NEW_SHA: &str = "6e5b8f4d0a2c7b9d1f3a5c6e8d0b2f4a7c9e1b3d";
const BODY: &str = "## Acceptance criteria\n\n- An empty file reads as no records.\n";
const NOT_A_NAME: &str = "is not a branch name GitHub can take: it must be 1 to 1,024 bytes, \
with no control or hidden character and no part that is empty, \".\" or \"..\".";
const UNEXPECTED: &str = "octo/alpha: GitHub sent an unexpected answer";

/// `octo/alpha`'s record, as the plugin's sync stores it.
fn alpha() -> Item {
    Item::new("github.com/octo/alpha", "octo/alpha").with_fields(json!({
        "repository": "github.com/octo/alpha",
        "default_branch": "main",
    }))
}

/// `open_pull_request` on `alpha()` with `inputs`, resource `repository`.
fn open(inputs: Value) -> ActionRequest {
    ActionRequest::new("open_pull_request", inputs, settings(&["octo/alpha"]))
        .with_resource(Some("repository".into()))
        .with_target(Some(alpha()))
}

/// head HEAD, base "main", title "Parser reads an empty file", body BODY.
fn inputs() -> Value {
    json!({
        "head": HEAD,
        "base": "main",
        "title": "Parser reads an empty file",
        "body": BODY,
    })
}

fn branch_url(encoded: &str) -> String {
    format!("{REPO}/branches/{encoded}")
}

fn pulls_url(head: &str, base: &str) -> String {
    format!("{REPO}/pulls?state=open&head=octo:{head}&base={base}&per_page=1")
}

/// GitHub with HEAD at `sha`, `main`, and `open` as the open pull requests.
fn github(sha: &str, open: &Value) -> Scripted {
    Scripted::new()
        .ok_json(
            &branch_url(HEAD),
            &json!({"name": HEAD, "commit": {"sha": sha}}),
        )
        .ok_json(
            &branch_url("main"),
            &json!({"name": "main", "commit": {"sha": NEW_SHA}}),
        )
        .ok_json(&pulls_url(HEAD, "main"), open)
}

/// GitHub with a head at SHA and a base, each at its address as `encoded`
/// writes it (`head` and `base` here are already encoded), and no open pull
/// request.
fn github_with(head: &str, base: &str) -> Scripted {
    Scripted::new()
        .ok_json(&branch_url(head), &json!({"commit": {"sha": SHA}}))
        .ok_json(&branch_url(base), &json!({"commit": {"sha": NEW_SHA}}))
        .ok_json(&pulls_url(head, base), &json!([]))
}

/// `inputs()` with `head` and `base` as typed.
fn between(head: &str, base: &str) -> ActionRequest {
    let mut inputs = inputs();
    inputs["head"] = json!(head);
    inputs["base"] = json!(base);
    open(inputs)
}

/// `inputs()` with `key` set to `value`.
fn with(key: &str, value: Value) -> ActionRequest {
    let mut inputs = inputs();
    inputs[key] = value;
    open(inputs)
}

/// `inputs()` without `key`.
fn without(key: &str) -> ActionRequest {
    let mut inputs = inputs();
    if let Some(object) = inputs.as_object_mut() {
        object.remove(key);
    }
    open(inputs)
}

fn missing(key: &str) -> PluginError {
    PluginError::Other {
        message: format!("input {key:?} is missing"),
    }
}

fn unexpected() -> PluginError {
    PluginError::Other {
        message: UNEXPECTED.into(),
    }
}

/// What `a_name_git_would_refuse_reaches_no_address` expects of `name`.
fn not_a_name(name: &str) -> PluginError {
    let shown: String = name.chars().take(200).collect();
    let mut quoted = format!("{shown:?}");
    for c in HIDDEN {
        quoted = quoted.replace(c, &format!("\\u{{{:x}}}", u32::from(c)));
    }
    refused(&format!("{quoted} {NOT_A_NAME}"))
}

#[test]
fn a_pull_request_is_one_post_planned_after_three_reads() {
    let host = github(SHA, &json!([]));
    let plan = GitHub.plan_action(&host, open(inputs())).unwrap();
    plan.validate().unwrap();
    assert_eq!(
        plan.summary,
        "Open a pull request in octo/alpha: agent/mercury-1a2b3c4d into main"
    );
    assert_eq!(
        plan.details,
        [
            "agent/mercury-1a2b3c4d is at 5d4a7e3 on GitHub now.",
            "Opened as the account of the GitHub sign-in.",
            "Titled \"Parser reads an empty file\"."
        ]
    );
    assert_eq!(plan.source_version.as_deref(), Some(SHA));
    assert_eq!(plan.requests.len(), 1);
    let r = &plan.requests[0];
    assert_eq!(
        (r.method, r.url.as_str()),
        (
            HttpMethod::Post,
            "https://api.github.com/repos/octo/alpha/pulls"
        )
    );
    assert_write(r);
    assert_eq!(
        r.body.as_deref().unwrap(),
        serde_json::to_vec(&json!({
            "title": "Parser reads an empty file", "head": HEAD, "base": "main",
            "body": BODY, "draft": false }))
        .unwrap()
    );
    assert_eq!(
        host.urls(),
        [
            branch_url(HEAD),
            branch_url("main"),
            pulls_url(HEAD, "main")
        ]
    );
    assert_all_standard(&host);
}

#[test]
fn a_draft_is_said_and_sent_and_no_body_is_an_empty_one() {
    let plan = |req| GitHub.plan_action(&github(SHA, &json!([])), req).unwrap();

    let drafted = plan(with("draft", json!(true)));
    drafted.validate().unwrap();
    assert_eq!(
        drafted.details,
        [
            "agent/mercury-1a2b3c4d is at 5d4a7e3 on GitHub now.",
            "Opened as the account of the GitHub sign-in.",
            "Titled \"Parser reads an empty file\".",
            "As a draft."
        ]
    );
    assert_eq!(body_of(&drafted.requests[0])["draft"], json!(true));

    for not_true in [json!(false), Value::Null, json!("true"), json!(1)] {
        let plain = plan(with("draft", not_true));
        plain.validate().unwrap();
        assert_eq!(plain.details.len(), 3);
        assert_eq!(body_of(&plain.requests[0])["draft"], json!(false));
    }
    let absent = plan(without("draft"));
    absent.validate().unwrap();
    assert_eq!(absent.details.len(), 3);
    assert_eq!(body_of(&absent.requests[0])["draft"], json!(false));

    for no_body in [plan(without("body")), plan(with("body", Value::Null))] {
        no_body.validate().unwrap();
        assert_eq!(body_of(&no_body.requests[0])["body"], json!(""));
    }
}

#[test]
fn a_long_title_is_cut_in_its_detail_and_sent_whole() {
    let title = "t".repeat(65_536);
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), with("title", json!(title)))
        .unwrap();
    plan.validate().unwrap();
    // The whole detail is cut to 512 characters: `Titled "` is 8, so 504 t's
    // follow and the closing `".` is cut off.
    assert_eq!(plan.details[2], format!("Titled \"{}", "t".repeat(504)));
    assert_eq!(plan.details[2].chars().count(), 512);
    assert_eq!(body_of(&plan.requests[0])["title"], json!(title));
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

/// No text of `plan` holds a hidden character.
fn assert_no_hidden_text(plan: &ActionPlan) {
    for text in plan.details.iter().chain([&plan.summary]) {
        assert!(
            !text.chars().any(smithagents_plugin_protocol::text::hidden),
            "hidden character in {text:?}"
        );
    }
}

#[test]
fn a_title_past_a_long_description_is_shown_quoted_with_its_hidden_character_escaped() {
    // The title sorts after the body in the sent request, past what the sheet shows
    // of a long description: its detail is the owner's only sight of it.
    let mut req = with("title", json!("Fix parser\u{202E}gnp.exe"));
    req.inputs["body"] = json!("x".repeat(9_000));
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), req)
        .unwrap_or_else(|e| panic!("the plan: {e:?}"));
    plan.validate().unwrap();
    assert_no_hidden_text(&plan);
    assert_eq!(plan.details[2], "Titled \"Fix parser\\u{202e}gnp.exe\".");
    assert_eq!(
        body_of(&plan.requests[0])["title"],
        json!("Fix parser\u{202E}gnp.exe")
    );
}

#[test]
fn every_hidden_character_is_escaped_in_a_title() {
    for c in HIDDEN {
        let plan = GitHub
            .plan_action(
                &github(SHA, &json!([])),
                with("title", json!(format!("a{c}b"))),
            )
            .unwrap_or_else(|e| panic!("the plan: {e:?}"));
        plan.validate().unwrap();
        assert_no_hidden_text(&plan);
        assert_eq!(
            plan.details[2],
            format!("Titled \"a\\u{{{:x}}}b\".", u32::from(c)),
            "{c:?}"
        );
    }
}

#[test]
fn a_branch_name_is_encoded_in_each_address_and_sent_as_typed() {
    for (head, enc) in [
        (
            "feat/a b#c?d%e+f&g=h/é~_.-",
            "feat/a%20b%23c%3Fd%25e%2Bf%26g%3Dh/%C3%A9~_.-",
        ),
        ("a\\..\\..\\user", "a%5C..%5C..%5Cuser"),
        ("%2e%2e/%2E%2e/user", "%252e%252e/%252E%252e/user"),
    ] {
        let host = github_with(enc, "release/1.0");
        let plan = GitHub
            .plan_action(&host, between(head, "release/1.0"))
            .unwrap();
        plan.validate().unwrap();
        assert_eq!(
            plan.summary,
            format!("Open a pull request in octo/alpha: {head} into release/1.0")
        );
        assert_eq!(
            plan.details[0],
            format!("{head} is at 5d4a7e3 on GitHub now.")
        );
        let body = body_of(&plan.requests[0]);
        assert_eq!(
            (&body["head"], &body["base"]),
            (&json!(head), &json!("release/1.0"))
        );
        assert_eq!(
            host.urls(),
            [
                branch_url(enc),
                branch_url("release/1.0"),
                pulls_url(enc, "release/1.0")
            ]
        );
        assert_all_standard(&host);
    }
}

#[test]
fn a_base_is_encoded_in_its_addresses_too() {
    let enc = "rel/a%20b%23c%2Bd";
    let host = github_with(HEAD, enc);
    let plan = GitHub
        .plan_action(&host, between(HEAD, "rel/a b#c+d"))
        .unwrap_or_else(|e| panic!("{e:?}"));
    plan.validate().unwrap();
    assert_eq!(body_of(&plan.requests[0])["base"], json!("rel/a b#c+d"));
    assert_eq!(
        host.urls(),
        [branch_url(HEAD), branch_url(enc), pulls_url(HEAD, enc)]
    );
}

#[test]
fn a_name_of_1024_bytes_is_planned() {
    let head = format!("agent/{}", "x".repeat(1018));
    assert_eq!(head.len(), 1024);
    let host = github_with(&head, "main");
    let plan = GitHub.plan_action(&host, between(&head, "main")).unwrap();
    plan.validate().unwrap();
    assert_eq!(
        host.urls(),
        [
            branch_url(&head),
            branch_url("main"),
            pulls_url(&head, "main")
        ]
    );

    // Both names at the most: the plan is planned and passes `validate`.
    let base = format!("rel/{}", "y".repeat(1020));
    assert_eq!(base.len(), 1024);
    let host = github_with(&head, &base);
    let plan = GitHub.plan_action(&host, between(&head, &base)).unwrap();
    plan.validate().unwrap();
    assert_eq!(
        host.urls(),
        [
            branch_url(&head),
            branch_url(&base),
            pulls_url(&head, &base)
        ]
    );
}

#[test]
fn a_name_git_would_refuse_reaches_no_address() {
    let long = "x".repeat(1025);
    let names = [
        "",
        long.as_str(),
        "agent/\tx",
        "agent/\u{7f}x",
        "a/../b",
        "..",
        "../../../user",
        "../../../../user",
        "./x",
        "a/./b",
        "a//b",
        "/a",
        "a/",
    ];
    for name in names {
        let host = Scripted::new();
        assert_eq!(
            GitHub.plan_action(&host, between(name, "main")),
            Err(not_a_name(name))
        );
        assert_eq!(
            GitHub.plan_action(&host, between(HEAD, name)),
            Err(not_a_name(name))
        );
        assert!(host.urls().is_empty(), "{name:?}");
    }
    assert_eq!(
        not_a_name(&long),
        refused(&format!("\"{}\" {NOT_A_NAME}", "x".repeat(200)))
    );

    let host = Scripted::new();
    for key in ["head", "base"] {
        for value in [None, Some(Value::Null), Some(json!(7))] {
            let req = match value {
                Some(value) => with(key, value),
                None => without(key),
            };
            assert_eq!(GitHub.plan_action(&host, req), Err(missing(key)), "{key}");
        }
    }
    assert_eq!(
        GitHub.plan_action(&host, without("title")),
        Err(missing("title"))
    );
    assert_eq!(
        GitHub.plan_action(&host, with("title", json!(7))),
        Err(missing("title"))
    );
    assert!(host.urls().is_empty());
}

#[test]
fn a_branch_with_a_hidden_character_reaches_no_address() {
    for c in HIDDEN {
        let name = format!("agent/a{c}b");
        let host = Scripted::new();
        assert_eq!(
            GitHub.plan_action(&host, between(&name, "main")),
            Err(not_a_name(&name)),
            "head {c:?}"
        );
        assert_eq!(
            GitHub.plan_action(&host, between(HEAD, &name)),
            Err(not_a_name(&name)),
            "base {c:?}"
        );
        assert!(host.urls().is_empty(), "{c:?}");
    }
}

#[test]
fn a_record_that_names_no_repository_is_refused_with_nothing_read() {
    let host = Scripted::new();
    for id in [
        "evil.example/octo/alpha",
        "GITHUB.COM/octo/alpha",
        "github.com/octo/alpha/x",
        "github.com/octo",
        "github.com/../alpha",
        "github.com/octo/alpha#7",
        "github.com/octo/al pha",
        "https://github.com/octo/alpha",
        "",
    ] {
        let target = Item::new(id, "octo/alpha");
        let req = open(inputs()).with_target(Some(target));
        assert_eq!(
            GitHub.plan_action(&host, req),
            Err(refused("this record names no repository")),
            "{id:?}"
        );
    }
    assert_eq!(
        GitHub.plan_action(&host, open(inputs()).with_target(None)),
        Err(refused("this record names no repository"))
    );
    assert_eq!(
        GitHub.plan_action(&host, open(inputs()).with_resource(Some("issue".into()))),
        Err(refused("the action does not apply to that resource"))
    );
    assert!(host.urls().is_empty());
}

#[test]
fn a_branch_github_does_not_have_is_refused_with_nothing_planned() {
    let missing_branch = |url: &str| {
        Scripted::new().on(url, 404, &[], br#"{"message":"Branch not found"}"#.to_vec())
    };
    let host = missing_branch(&branch_url(HEAD));
    assert_eq!(
        GitHub.plan_action(&host, open(inputs())),
        Err(refused(
            "agent/mercury-1a2b3c4d is not on GitHub in octo/alpha: push or deliver it first."
        ))
    );
    assert_eq!(host.urls(), [branch_url(HEAD)]);

    // The head there, the base answered 404.
    let host = Scripted::new()
        .ok_json(&branch_url(HEAD), &json!({"commit": {"sha": SHA}}))
        .on(&branch_url("main"), 404, &[], b"{}".to_vec());
    assert_eq!(
        GitHub.plan_action(&host, open(inputs())),
        Err(refused("main is not a branch of octo/alpha on GitHub."))
    );
    assert_eq!(host.urls(), [branch_url(HEAD), branch_url("main")]);

    // A head read answered 401, then 301: one read each.
    let host = Scripted::new().on(&branch_url(HEAD), 401, &[], b"{}".to_vec());
    assert_eq!(
        GitHub.plan_action(&host, open(inputs())),
        Err(PluginError::Auth {
            message: "GitHub rejected the token".into()
        })
    );
    assert_eq!(host.urls(), [branch_url(HEAD)]);
    let host = Scripted::new().on(&branch_url(HEAD), 301, &[], b"{}".to_vec());
    match GitHub.plan_action(&host, open(inputs())) {
        Err(PluginError::Settings { message }) => assert!(message.contains("moved"), "{message}"),
        other => panic!("not a settings error: {other:?}"),
    }
    assert_eq!(host.urls(), [branch_url(HEAD)]);
}

#[test]
fn an_open_pull_request_from_the_head_into_the_base_refuses_the_plan() {
    let link = "https://github.com/octo/alpha/pull/12";
    let (head, base) = (json!({"ref": HEAD}), json!({"ref": "main"}));
    for (entry, sentence) in [
        (
            json!({"number": 12, "html_url": link, "head": head, "base": base}),
            format!("Pull request #12 from {HEAD} into main is open already: {link}."),
        ),
        (
            json!({"number": 12, "html_url": "https://evil.example/octo/alpha/pull/12",
                    "head": head, "base": base}),
            format!("Pull request #12 from {HEAD} into main is open already."),
        ),
        (
            json!({"html_url": link, "head": head, "base": base}),
            format!("A pull request from {HEAD} into main is open already: {link}."),
        ),
        (
            json!({"head": head, "base": base}),
            format!("A pull request from {HEAD} into main is open already."),
        ),
    ] {
        assert_eq!(
            GitHub.plan_action(&github(SHA, &json!([entry])), open(inputs())),
            Err(refused(&sentence))
        );
    }
    // One from another branch first, then #12 from HEAD into main: refused by #12.
    let other = json!({"number": 9, "head": {"ref": "agent/venus-5e6f7a8b"}, "base": base});
    let twelve = json!({"number": 12, "html_url": link, "head": head, "base": base});
    assert_eq!(
        GitHub.plan_action(&github(SHA, &json!([other, twelve])), open(inputs())),
        Err(refused(&format!(
            "Pull request #12 from {HEAD} into main is open already: {link}."
        )))
    );
}

#[test]
fn an_open_pull_request_of_another_branch_refuses_nothing() {
    let main = json!({"ref": "main"});
    let lists = [
        json!([{"number": 9, "head": {"ref": "agent/venus-5e6f7a8b"}, "base": main}]),
        json!([{"number": 9, "head": {"ref": HEAD}, "base": {"ref": "release/1.0"}}]),
        // Refs are compared byte for byte.
        json!([{"number": 9, "head": {"ref": "AGENT/MERCURY-1A2B3C4D"}, "base": main}]),
        json!([{"number": 9}]),
        json!([{}]),
        json!([{"number": 9, "head": {"ref": 7}, "base": main}]),
        // Strings, not objects.
        json!([{"number": 9, "head": HEAD, "base": "main"}]),
        // No base.
        json!([{"number": 9, "head": {"ref": HEAD}}]),
        json!(["x"]),
        json!([null]),
        json!([7]),
    ];
    let expected = GitHub
        .plan_action(&github(SHA, &json!([])), open(inputs()))
        .unwrap();
    for list in lists {
        let plan = GitHub
            .plan_action(&github(SHA, &list), open(inputs()))
            .unwrap_or_else(|e| panic!("{list}: {e:?}"));
        plan.validate().unwrap();
        assert!(plan.sends_the_same(&expected), "{list}");
        assert_eq!(plan.details, expected.details, "{list}");
    }
}

#[test]
fn an_answer_of_another_shape_plans_nothing() {
    let main = json!({"commit": {"sha": NEW_SHA}});
    let heads = [
        json!([]),
        json!({}),
        json!({"commit": null}),
        json!({"commit": {"sha": 7}}),
        json!({"commit": {"sha": &SHA[..39]}}),
        json!({"commit": {"sha": format!("{SHA}a")}}),
        json!({"commit": {"sha": "g".repeat(40)}}),
    ];
    for head in heads {
        let host = Scripted::new().ok_json(&branch_url(HEAD), &head);
        assert_eq!(
            GitHub.plan_action(&host, open(inputs())),
            Err(unexpected()),
            "{head}"
        );
    }
    for pulls in [json!({}), json!("none"), Value::Null] {
        let host = Scripted::new()
            .ok_json(&branch_url(HEAD), &json!({"commit": {"sha": SHA}}))
            .ok_json(&branch_url("main"), &main)
            .ok_json(&pulls_url(HEAD, "main"), &pulls);
        assert_eq!(
            GitHub.plan_action(&host, open(inputs())),
            Err(unexpected()),
            "{pulls}"
        );
    }
}

#[test]
fn the_same_answers_plan_the_same_and_a_new_commit_plans_another() {
    let plan = |sha| {
        GitHub
            .plan_action(&github(sha, &json!([])), open(inputs()))
            .unwrap()
    };
    assert!(plan(SHA).sends_the_same(&plan(SHA)));
    let pushed = plan(NEW_SHA);
    pushed.validate().unwrap();
    assert!(!plan(SHA).sends_the_same(&pushed));
    assert_eq!(pushed.requests, plan(SHA).requests);
    assert_eq!(pushed.source_version.as_deref(), Some(NEW_SHA));
    assert_eq!(
        pushed.details[0],
        "agent/mercury-1a2b3c4d is at 6e5b8f4 on GitHub now."
    );
}

/// `inputs()` with `closes` set to `closes`.
fn closing(closes: Value) -> ActionRequest {
    let mut inputs = inputs();
    inputs["closes"] = closes;
    open(inputs)
}

#[test]
fn closing_an_issue_is_said_and_adds_githubs_word_to_the_body() {
    let plan = GitHub
        .plan_action(
            &github(SHA, &json!([])),
            closing(json!("github.com/octo/alpha#7")),
        )
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(
        plan.details,
        [
            "agent/mercury-1a2b3c4d is at 5d4a7e3 on GitHub now.",
            "Opened as the account of the GitHub sign-in.",
            "Titled \"Parser reads an empty file\".",
            "It closes #7 when it merges."
        ]
    );
    assert_eq!(
        body_of(&plan.requests[0])["body"],
        json!(format!("{BODY}\n\nCloses #7"))
    );

    // A draft as well: the draft's detail comes before the closing one, and the
    // request is, byte for byte, the members in the plugin's order.
    let mut drafted = inputs();
    drafted["closes"] = json!("github.com/octo/alpha#7");
    drafted["draft"] = json!(true);
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), open(drafted))
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(
        plan.details[3..],
        ["As a draft.", "It closes #7 when it merges."]
    );
    assert_eq!(
        plan.requests[0].body.as_deref().unwrap(),
        serde_json::to_vec(&json!({
            "title": "Parser reads an empty file", "head": HEAD, "base": "main",
            "body": format!("{BODY}\n\nCloses #7"), "draft": true }))
        .unwrap()
    );

    // No description: the body is the closing word alone.
    let mut bare = inputs();
    bare["closes"] = json!("github.com/octo/alpha#7");
    bare.as_object_mut().unwrap().remove("body");
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), open(bare))
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(body_of(&plan.requests[0])["body"], json!("\n\nCloses #7"));

    // The most a number can be.
    let plan = GitHub
        .plan_action(
            &github(SHA, &json!([])),
            closing(json!("github.com/octo/alpha#18446744073709551615")),
        )
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(
        plan.details[3],
        "It closes #18446744073709551615 when it merges."
    );

    // `null` is no closing: Task 2's three details, the body as typed.
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), closing(Value::Null))
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(plan.details.len(), 3);
    assert_eq!(body_of(&plan.requests[0])["body"], json!(BODY));
}

#[test]
fn closing_into_another_base_says_github_closes_nothing_then() {
    let mut req = between(HEAD, "release/1.0");
    req.inputs["closes"] = json!("github.com/octo/alpha#7");
    let plan = GitHub
        .plan_action(&github_with(HEAD, "release/1.0"), req)
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(
        plan.details[3],
        "GitHub closes #7 only when a pull request merges into main."
    );
    assert_eq!(
        body_of(&plan.requests[0])["body"],
        json!(format!("{BODY}\n\nCloses #7"))
    );

    // A default branch of 1,024 bytes, the most the repository sync stores: the
    // whole detail is cut to 512 characters, so after the 54 characters of
    // "GitHub closes #7 only when a pull request merges into " come 458 of the
    // name, and no full stop.
    let long = format!("release/{}", "r".repeat(1016));
    assert_eq!(long.len(), 1024);
    let mut req = between(HEAD, "release/1.0");
    req.inputs["closes"] = json!("github.com/octo/alpha#7");
    let mut record = alpha();
    record.fields["default_branch"] = json!(long);
    req.target = Some(record);
    let plan = GitHub
        .plan_action(&github_with(HEAD, "release/1.0"), req)
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(
        plan.details[3],
        format!(
            "GitHub closes #7 only when a pull request merges into {}",
            &long[..458]
        )
    );
    assert_eq!(plan.details[3].chars().count(), 512);
}

#[test]
fn closing_on_a_record_without_a_default_branch_says_so() {
    for fields in [
        json!({"repository": "github.com/octo/alpha"}),
        json!({"repository": "github.com/octo/alpha", "default_branch": null}),
        json!({"repository": "github.com/octo/alpha", "default_branch": 7}),
        json!({"repository": "github.com/octo/alpha", "default_branch": ""}),
    ] {
        let mut req = closing(json!("github.com/octo/alpha#7"));
        let mut record = alpha();
        record.fields = fields.clone();
        req.target = Some(record);
        let plan = GitHub.plan_action(&github(SHA, &json!([])), req).unwrap();
        plan.validate().unwrap();
        assert_eq!(
            plan.details[3],
            "GitHub closes #7 only if this pull request merges into \
             the repository's default branch.",
            "{fields}"
        );
        assert_eq!(
            body_of(&plan.requests[0])["body"],
            json!(format!("{BODY}\n\nCloses #7"))
        );
    }
}

#[test]
fn an_issue_of_another_repository_is_refused_before_anything_is_read() {
    for closes in [
        json!("github.com/octo/beta#7"),
        json!("github.com/octo/alpha"),
        json!("github.com/octo/alpha#"),
        json!("github.com/octo/alpha#0"),
        json!("github.com/octo/alpha#+7"),
        json!("github.com/octo/alpha#-7"),
        json!("github.com/octo/alpha#7a"),
        json!("github.com/octo/alpha#7#8"),
        json!("github.com/octo/alpha#18446744073709551616"),
        json!("github.com/octo/alpha/#7"),
        json!("github.com/Octo/Alpha#7"),
        json!("#7"),
        json!("7"),
        json!(""),
        json!(7),
    ] {
        let host = Scripted::new();
        assert_eq!(
            GitHub.plan_action(&host, closing(closes.clone())),
            Err(refused("The issue to close is not in octo/alpha.")),
            "{closes}"
        );
        assert!(host.urls().is_empty(), "{closes}");
    }
}

/// The bytes a write sends.
fn body_bytes(req: &HttpRequest) -> Vec<u8> {
    req.body
        .clone()
        .unwrap_or_else(|| panic!("a write has a body"))
}

/// Every text of `plan`, and the body it sends, holds no hidden character.
fn assert_no_hidden(plan: &ActionPlan) {
    let sent = String::from_utf8_lossy(&body_bytes(&plan.requests[0])).into_owned();
    for text in std::iter::once(&plan.summary)
        .chain(&plan.details)
        .chain([&sent])
    {
        assert!(
            !text.chars().any(smithagents_plugin_protocol::text::hidden),
            "{text:?}"
        );
    }
}

#[test]
fn the_plan_adds_no_hidden_character() {
    // Into the default branch.
    let mut inputs = inputs();
    inputs["closes"] = json!("github.com/octo/alpha#7");
    inputs["draft"] = json!(true);
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), open(inputs))
        .unwrap();
    plan.validate().unwrap();
    assert_no_hidden(&plan);

    // Into another base.
    let mut req = between(HEAD, "release/1.0");
    req.inputs["closes"] = json!("github.com/octo/alpha#7");
    let plan = GitHub
        .plan_action(&github_with(HEAD, "release/1.0"), req)
        .unwrap();
    plan.validate().unwrap();
    assert_no_hidden(&plan);

    // On a record with no default branch.
    let mut req = closing(json!("github.com/octo/alpha#7"));
    let mut record = alpha();
    record.fields = json!({"repository": "github.com/octo/alpha"});
    req.target = Some(record);
    let plan = GitHub.plan_action(&github(SHA, &json!([])), req).unwrap();
    plan.validate().unwrap();
    assert_no_hidden(&plan);
}

#[test]
fn an_issue_number_with_leading_zeros_is_planned_and_sent_as_a_number() {
    let plan = GitHub
        .plan_action(
            &github(SHA, &json!([])),
            closing(json!("github.com/octo/alpha#007")),
        )
        .unwrap();
    plan.validate().unwrap();
    assert_eq!(plan.details[3], "It closes #7 when it merges.");
    assert_eq!(
        body_of(&plan.requests[0])["body"],
        json!(format!("{BODY}\n\nCloses #7"))
    );
}

/// What the plugin makes of GitHub answering `status` with `body` to the
/// planned POST. Completing reads nothing: the host given knows no address.
fn answered(status: u16, body: &[u8]) -> Result<ActionOutcome, PluginError> {
    let plan = GitHub
        .plan_action(&github(SHA, &json!([])), open(inputs()))
        .unwrap_or_else(|e| panic!("the plan: {e:?}"));
    plan.validate()
        .unwrap_or_else(|e| panic!("the plan breaks the contract: {e:?}"));
    let answer = HttpResponse::new(
        status,
        vec![("Content-Type".to_owned(), "application/json".to_owned())],
        body.to_vec(),
    );
    GitHub.complete_action(&Scripted::new(), open(inputs()), plan, vec![answer])
}

/// `answered` with `body` written as JSON.
fn answered_json(status: u16, body: &Value) -> Result<ActionOutcome, PluginError> {
    answered(
        status,
        &serde_json::to_vec(body).unwrap_or_else(|e| panic!("{e}")),
    )
}

/// The outcome of a pull request opened as number 12.
fn opened(message: &str, url: Option<&str>) -> Result<ActionOutcome, PluginError> {
    Ok(ActionOutcome::new(message)
        .with_url(url.map(str::to_owned))
        .with_sync(vec!["pull_request".into()]))
}

#[test]
fn an_opened_pull_request_is_done_with_its_number_and_link() {
    let link = "https://github.com/octo/alpha/pull/12";
    for status in [200, 201] {
        assert_eq!(
            answered_json(status, &json!({"number": 12, "html_url": link})),
            opened("Opened pull request #12", Some(link))
        );
        // No number, or none the plugin keeps: the link stays.
        for body in [
            json!({"html_url": link}),
            json!({"number": 0, "html_url": link}),
            json!({"number": "12", "html_url": link}),
        ] {
            assert_eq!(
                answered_json(status, &body),
                opened("Opened a pull request", Some(link)),
                "{body}"
            );
        }
        // A link off github.com, or none, is no link.
        for body in [
            json!({"number": 12, "html_url": "https://example.com/octo/alpha/pull/12"}),
            json!({"number": 12, "html_url": "http://github.com/octo/alpha/pull/12"}),
            json!({"number": 12}),
        ] {
            assert_eq!(
                answered_json(status, &body),
                opened("Opened pull request #12", None),
                "{body}"
            );
        }
        // An answer that is no JSON.
        assert_eq!(
            answered(status, b"not json"),
            opened("Opened a pull request", None)
        );
    }
    // Any other 2xx: GitHub accepted the request, and nothing else is read.
    for status in [202, 204, 299] {
        assert_eq!(
            answered_json(
                status,
                &json!({"number": 12, "html_url": "https://github.com/octo/alpha/pull/12"})
            ),
            opened(
                &format!("GitHub accepted the request to open a pull request (status {status})"),
                None
            )
        );
    }
}

#[test]
fn githubs_refusal_names_its_first_error() {
    let no_commits = json!({"message": "Validation Failed", "errors": [{"resource": "PullRequest",
        "code": "custom", "message": "No commits between main and agent/mercury-1a2b3c4d"}]});
    for status in [403, 404, 410, 422] {
        assert_eq!(
            answered_json(status, &no_commits),
            Err(refused(
                "GitHub refused: Validation Failed: No commits between main and agent/mercury-1a2b3c4d"
            )),
            "{status}"
        );
    }
    // An `errors` that shows nothing leaves the message alone.
    for errors in [
        json!([]),
        json!([{"code": "invalid"}]),
        json!([{"message": 7}]),
        json!([{"message": " \u{200b} "}]),
        json!({"message": "x"}),
    ] {
        assert_eq!(
            answered_json(
                422,
                &json!({"message": "Validation Failed", "errors": errors})
            ),
            Err(refused("GitHub refused: Validation Failed")),
            "{errors}"
        );
    }
    // `errors` without a message is no reason.
    assert_eq!(
        answered_json(422, &json!({"errors": [{"message": "hidden"}]})),
        Err(refused("GitHub returned status 422"))
    );
    // The two are cut to 200 characters together.
    assert_eq!(
        answered_json(
            422,
            &json!({"message": "m".repeat(150), "errors": [{"message": "e".repeat(100)}]})
        ),
        Err(refused(&format!(
            "GitHub refused: {}: {}",
            "m".repeat(150),
            "e".repeat(48)
        )))
    );
}

#[test]
fn the_other_answers_are_read_as_a_comments() {
    assert_eq!(
        answered(401, b"{}"),
        Err(PluginError::Auth {
            message: "GitHub rejected the token".into()
        })
    );
    for status in [409, 412] {
        assert_eq!(
            answered(status, b"{}"),
            Err(PluginError::Conflict {
                message: format!("GitHub returned status {status}")
            })
        );
    }
    for status in [400, 429, 500] {
        assert_eq!(
            answered(status, b"{}"),
            Err(PluginError::Http {
                message: format!("GitHub returned status {status}")
            })
        );
    }
}

#[test]
fn the_manifest_declares_open_pull_request_as_the_design_writes_it() {
    let source = include_str!("../plugin.toml");
    let strict = Manifest::parse_strict(source).unwrap();
    assert_eq!(strict.notes(), &[]);
    let a = strict.action("open_pull_request").unwrap();
    assert_eq!(
        (a.label.as_str(), a.effect, a.command.is_none()),
        ("Open pull request", Effect::Remote, true)
    );
    let to = a.applies_to.as_ref().unwrap();
    assert_eq!(
        (to.resources.as_slice(), to.scope),
        (&["repository".to_owned()][..], Scope::Row)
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
            ("head", "Branch", FieldType::Text, true, false, None),
            ("base", "Into branch", FieldType::Text, true, false, None),
            ("title", "Title", FieldType::Text, true, false, None),
            ("body", "Description", FieldType::Text, false, true, None),
            (
                "draft",
                "Open as a draft",
                FieldType::Bool,
                false,
                false,
                None
            ),
            (
                "closes",
                "Closes issue",
                FieldType::Text,
                false,
                false,
                Some("issue")
            ),
        ]
    );
    assert!(a
        .check_inputs(&json!({"head": HEAD, "base": "main", "title": "T"}))
        .is_ok());
    assert_eq!(
        a.check_inputs(&json!({"base": "main", "title": "T"})),
        Err(InputError::Missing("head".into()))
    );
}
