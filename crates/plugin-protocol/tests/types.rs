use chrono::TimeZone;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use smithagents_plugin_protocol::*;

fn item(id: &str) -> Item {
    Item {
        id: id.into(),
        title: "t".into(),
        url: None,
        updated_at: None,
        version: None,
        fields: json!({}),
    }
}

fn page(upserts: Vec<Item>) -> SyncPage {
    SyncPage {
        upserts,
        deletes: vec![],
        next_cursor: None,
        done: true,
        snapshot_complete: true,
    }
}

#[test]
fn valid_page_passes() {
    page(vec![item("1"), item("2")]).validate().unwrap();
}

#[test]
fn too_many_upserts() {
    let p = page((0..501).map(|i| item(&i.to_string())).collect());
    assert_eq!(
        p.validate().unwrap_err(),
        ContractError::TooManyUpserts(501)
    );
    page((0..500).map(|i| item(&i.to_string())).collect())
        .validate()
        .unwrap();
}

#[test]
fn too_many_deletes() {
    let mut p = page(vec![]);
    p.deletes = (0..501).map(|i| i.to_string()).collect();
    assert_eq!(
        p.validate().unwrap_err(),
        ContractError::TooManyDeletes(501)
    );
}

#[test]
fn fields_too_large() {
    let mut it = item("1");
    // `{"k":"<n>"}` is n + 8 bytes; make the whole object exactly 64 KiB + 1.
    it.fields = json!({"k": "x".repeat(65_536 + 1 - 8)});
    assert_eq!(serde_json::to_vec(&it.fields).unwrap().len(), 65_537);
    assert_eq!(
        page(vec![it.clone()]).validate().unwrap_err(),
        ContractError::FieldsTooLarge("1".into())
    );
    it.fields = json!({"k": "x".repeat(65_536 - 8)});
    page(vec![it]).validate().unwrap();
}

#[test]
fn fields_must_be_object() {
    let mut it = item("1");
    it.fields = json!([1]);
    assert_eq!(
        page(vec![it]).validate().unwrap_err(),
        ContractError::FieldsNotObject("1".into())
    );
}

#[test]
fn title_too_long() {
    let mut it = item("1");
    it.title = "é".repeat(513);
    assert_eq!(
        page(vec![it.clone()]).validate().unwrap_err(),
        ContractError::TitleTooLong("1".into())
    );
    it.title = "é".repeat(512);
    page(vec![it]).validate().unwrap();
}

#[test]
fn duplicate_and_empty_ids() {
    assert_eq!(
        page(vec![item("1"), item("1")]).validate().unwrap_err(),
        ContractError::DuplicateId("1".into())
    );
    assert_eq!(
        page(vec![item("")]).validate().unwrap_err(),
        ContractError::EmptyId
    );
    assert_eq!(
        page(vec![item(&"i".repeat(4097))]).validate().unwrap_err(),
        ContractError::IdTooLong
    );
}

#[test]
fn cursor_too_long() {
    let mut p = page(vec![]);
    p.next_cursor = Some("c".repeat(4097));
    assert_eq!(p.validate().unwrap_err(), ContractError::CursorTooLong);
    p.next_cursor = Some("c".repeat(4096));
    p.validate().unwrap();
}

fn with_url(url: &str) -> SyncPage {
    let mut it = item("1");
    it.url = Some(url.to_string());
    page(vec![it])
}

#[test]
fn item_url_must_be_an_absolute_http_url() {
    for ok in [
        "https://github.com/octo/repo/issues/1",
        "http://example.com",
        "https://example.com:8443/a?b=c#d",
    ] {
        with_url(ok).validate().unwrap();
    }
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "/relative/path",
        "relative/path",
        "",
        "github.com/octo/repo",
        "https://",
        "mailto:a@example.com",
        "data:text/html,hi",
        "https://exa mple.com/",
        "https://example.com/a b",
        " https://example.com/",
        "https://example.com/\n",
    ] {
        assert_eq!(
            with_url(bad).validate().unwrap_err(),
            ContractError::BadUrl("1".into()),
            "{bad:?}"
        );
    }
}

#[test]
fn item_url_and_version_at_most_4_kib() {
    let base = "https://example.com/";
    let longest = format!("{base}{}", "p".repeat(4096 - base.len()));
    assert_eq!(longest.len(), 4096);
    with_url(&longest).validate().unwrap();
    assert_eq!(
        with_url(&format!("{longest}p")).validate().unwrap_err(),
        ContractError::UrlTooLong("1".into())
    );

    let mut it = item("1");
    it.version = Some("v".repeat(4096));
    page(vec![it.clone()]).validate().unwrap();
    it.version = Some("v".repeat(4097));
    assert_eq!(
        page(vec![it]).validate().unwrap_err(),
        ContractError::VersionTooLong("1".into())
    );
}

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
    v: T,
) -> serde_json::Value {
    let json = serde_json::to_value(&v).unwrap();
    let back: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(back, v);
    json
}

fn request() -> HttpRequest {
    HttpRequest {
        method: HttpMethod::Post,
        url: "https://api.github.com/x".into(),
        headers: vec![("accept".into(), "json".into())],
        body: Some(vec![1, 2, 3]),
        auth: Some(Auth::Bearer {
            secret: "token".into(),
        }),
    }
}

#[test]
fn envelopes_round_trip() {
    let sync = SyncRequest {
        resource: "issue".into(),
        cursor: None,
        settings: json!({}),
    };
    let mut full = item("1");
    full.updated_at = Some(chrono::Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap());
    full.fields = json!({"a": 1});
    round_trip(PluginCall::Sync {
        call: 7,
        request: sync,
    });
    round_trip(PluginReply::Sync(Ok(page(vec![full]))));
    round_trip(PluginReply::Sync(Err(PluginError::RateLimited {
        retry_after_secs: 5,
        message: "slow".into(),
    })));
    round_trip(PluginReply::Panicked {
        message: "boom".into(),
    });
    round_trip(PluginReply::BadCall {
        message: "bad".into(),
    });
    round_trip(HostCall::Log {
        call: 1,
        level: LogLevel::Warn,
        message: "m".into(),
    });
    round_trip(HostReply::Done);
    round_trip(HostReply::BadCall {
        message: "bad".into(),
    });
    round_trip(HostReply::Http(Err(HttpError::Timeout)));

    let call = round_trip(HostCall::Http {
        call: 2,
        request: request(),
    });
    assert_eq!(call["type"], "http");
    assert_eq!(call["request"]["body"], "AQID");

    let resp = HttpResponse {
        status: 200,
        headers: vec![],
        body: vec![1, 2, 3],
    };
    let reply = round_trip(HostReply::Http(Ok(resp)));
    assert_eq!(reply["type"], "http");
    assert_eq!(reply["Ok"]["body"], "AQID");
}

#[test]
fn header_lookup_is_case_insensitive() {
    let resp = HttpResponse {
        status: 200,
        headers: vec![
            ("Content-Type".into(), "a".into()),
            ("link".into(), "next".into()),
            ("Link".into(), "later".into()),
        ],
        body: vec![],
    };
    assert_eq!(resp.header("LINK"), Some("next"));
    assert_eq!(resp.header("missing"), None);
}

#[test]
fn http_error_display() {
    assert_eq!(
        HttpError::Denied {
            reason: "host not allowed".into()
        }
        .to_string(),
        "denied: host not allowed"
    );
    assert_eq!(
        HttpError::SecretMissing {
            key: "token".into()
        }
        .to_string(),
        "secret missing: token"
    );
}

#[test]
fn the_crates_in_the_contract_are_named_through_it() {
    // A plugin that names these types through the protocol crate always has
    // the versions the contract was built with, whatever it depends on itself.
    use smithagents_plugin_protocol::{chrono, semver, serde_json};

    let item = Item {
        id: "a".into(),
        title: "A".into(),
        url: None,
        updated_at: Some(chrono::DateTime::<chrono::Utc>::UNIX_EPOCH),
        version: None,
        fields: serde_json::json!({}),
    };
    let page = SyncPage {
        upserts: vec![item],
        deletes: vec![],
        next_cursor: None,
        done: true,
        snapshot_complete: false,
    };
    assert_eq!(page.validate(), Ok(()));
    let manifest = smithagents_plugin_protocol::Manifest::parse(
        "id = \"github\"\nname = \"GitHub\"\nversion = \"1.2.3\"\ncontract = 1\nhost = \"in-process\"\n",
    )
    .unwrap();
    assert_eq!(manifest.version, semver::Version::new(1, 2, 3));
}

/// A run of `comment` on issue 7 of a made-up repository.
fn action_request() -> ActionRequest {
    let mut issue = item("7");
    issue.updated_at = Some(chrono::Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap());
    issue.fields = json!({"repository": "octo-org/widgets"});
    ActionRequest {
        action: "comment".into(),
        resource: Some("issue".into()),
        target: Some(issue),
        inputs: json!({"body": "Looks good."}),
        settings: json!({"repositories": ["octo-org/widgets"]}),
    }
}

/// A plan of `n` requests, each a comment on its own issue.
fn plan(n: usize) -> ActionPlan {
    ActionPlan {
        summary: "Comment on octo-org/widgets#7".into(),
        details: vec!["The comment: Looks good.".into()],
        requests: (0..n)
            .map(|k| HttpRequest {
                method: HttpMethod::Post,
                url: format!(
                    "https://api.github.com/repos/octo-org/widgets/issues/{}/comments",
                    7 + k
                ),
                headers: vec![("accept".into(), "application/vnd.github+json".into())],
                body: Some(br#"{"body":"Looks good."}"#.to_vec()),
                auth: Some(Auth::Bearer {
                    secret: "token".into(),
                }),
            })
            .collect(),
        source_version: Some("2026-01-02T03:04:05Z".into()),
    }
}

fn response(status: u16) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".into(), "application/json".into())],
        body: br#"{"id":1}"#.to_vec(),
    }
}

fn outcome(url: Option<&str>) -> ActionOutcome {
    ActionOutcome {
        message: "Commented".into(),
        url: url.map(Into::into),
        sync: vec!["issue".into()],
    }
}

#[test]
fn the_action_calls_and_replies_round_trip() {
    let call = round_trip(PluginCall::PlanAction {
        call: 3,
        request: action_request(),
    });
    assert_eq!(call["type"], "plan_action");
    let call = round_trip(PluginCall::CompleteAction {
        call: 4,
        request: action_request(),
        plan: plan(1),
        responses: vec![response(201)],
    });
    assert_eq!(call["type"], "complete_action");
    assert_eq!(
        call["plan"]["requests"][0]["body"],
        "eyJib2R5IjoiTG9va3MgZ29vZC4ifQ=="
    );
    round_trip(PluginReply::PlanAction(Ok(plan(2))));
    round_trip(PluginReply::PlanAction(Err(PluginError::Refused {
        message: "no".into(),
    })));
    round_trip(PluginReply::CompleteAction(Ok(outcome(Some(
        "https://github.com/octo-org/widgets/issues/7",
    )))));
    round_trip(PluginReply::CompleteAction(Err(PluginError::Conflict {
        message: "moved".into(),
    })));
    assert_eq!(
        serde_json::to_value(PluginError::Refused {
            message: "no".into()
        })
        .unwrap(),
        json!({"type": "refused", "message": "no"})
    );
    assert_eq!(
        serde_json::to_value(PluginError::Conflict {
            message: "moved".into()
        })
        .unwrap(),
        json!({"type": "conflict", "message": "moved"})
    );
    // An action's request without a target or a resource.
    round_trip(PluginCall::PlanAction {
        call: 5,
        request: ActionRequest {
            action: "tidy".into(),
            resource: None,
            target: None,
            inputs: json!({}),
            settings: json!({}),
        },
    });
}

#[test]
fn a_plan_is_checked_against_the_contracts_limits() {
    assert_eq!(
        (
            MAX_PLAN_REQUESTS,
            MAX_PLAN_DETAILS,
            MAX_PLAN_TEXT_BYTES,
            MAX_PLAN_BODY_BYTES,
            MAX_PLAN_URL_BYTES,
            MAX_SOURCE_VERSION_BYTES
        ),
        (10, 20, 4096, 1024 * 1024, 4096, 4096)
    );
    assert!(plan(1).validate().is_ok() && plan(10).validate().is_ok());
    assert_eq!(
        plan(0).validate().unwrap_err(),
        ContractError::PlanRequests(0)
    );
    assert_eq!(
        plan(11).validate().unwrap_err(),
        ContractError::PlanRequests(11)
    );

    let with = |change: &dyn Fn(&mut ActionPlan)| {
        let mut p = plan(2);
        change(&mut p);
        p.validate()
    };
    for blank in ["", " ", " \u{200b} ", "\n\t\u{2028}"] {
        assert_eq!(
            with(&|p| p.summary = blank.into()).unwrap_err(),
            ContractError::NoPlanSummary,
            "{blank:?}"
        );
    }
    assert_eq!(
        with(&|p| p.details = vec!["d".into(); 21]).unwrap_err(),
        ContractError::TooManyPlanDetails(21)
    );
    assert!(with(&|p| p.details = vec!["d".into(); 20]).is_ok());
    assert!(with(&|p| p.details.clear()).is_ok());
    for (text, ok) in [("x".repeat(4096), true), ("x".repeat(4097), false)] {
        for result in [
            with(&|p| p.details = vec![text.clone()]),
            with(&|p| p.summary = text.clone()),
        ] {
            if ok {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err(), ContractError::PlanTextTooLong);
            }
        }
    }
    // The bodies together: two of 512 KiB are the most, one byte more is
    // too many.
    let half = 512 * 1024;
    assert!(with(&|p| p
        .requests
        .iter_mut()
        .for_each(|r| r.body = Some(vec![b'x'; half])))
    .is_ok());
    assert_eq!(
        with(&|p| {
            p.requests[0].body = Some(vec![b'x'; half]);
            p.requests[1].body = Some(vec![b'x'; half + 1]);
        })
        .unwrap_err(),
        ContractError::PlanBodiesTooLarge
    );
    let base = "https://api.github.com/";
    let longest = format!("{base}{}", "p".repeat(4096 - base.len()));
    assert!(with(&|p| p.requests[1].url = longest.clone()).is_ok());
    assert_eq!(
        with(&|p| p.requests[1].url = format!("{longest}p")).unwrap_err(),
        ContractError::PlanUrlTooLong
    );
    assert!(with(&|p| p.source_version = Some("v".repeat(4096))).is_ok());
    assert!(with(&|p| p.source_version = None).is_ok());
    assert_eq!(
        with(&|p| p.source_version = Some("v".repeat(4097))).unwrap_err(),
        ContractError::SourceVersionTooLong
    );
    // Each request's headers: at most 32, of at most 8 KiB, names and
    // values together.
    assert_eq!((MAX_PLAN_HEADERS, MAX_PLAN_HEADER_BYTES), (32, 8192));
    let headers = |n: usize| -> Vec<(String, String)> {
        (0..n)
            .map(|k| (format!("x-fixture-{k}"), "v".into()))
            .collect()
    };
    assert!(with(&|p| p.requests[1].headers = headers(32)).is_ok());
    assert_eq!(
        with(&|p| p.requests[1].headers = headers(33)).unwrap_err(),
        ContractError::TooManyPlanHeaders(33)
    );
    let sized = |bytes: usize| -> Vec<(String, String)> {
        let name = "x-fixture";
        vec![
            ("accept".into(), "text/plain".into()),
            (
                name.into(),
                "v".repeat(bytes - name.len() - "accepttext/plain".len()),
            ),
        ]
    };
    assert!(with(&|p| p.requests[1].headers = sized(8192)).is_ok());
    assert_eq!(
        with(&|p| p.requests[1].headers = sized(8193)).unwrap_err(),
        ContractError::PlanHeadersTooLarge
    );
    // A request's headers are its own: two at the limit pass together.
    assert!(with(&|p| p.requests.iter_mut().for_each(|r| r.headers = sized(8192))).is_ok());
    // Counted before any is read: 33 too large ones are too many.
    assert_eq!(
        with(&|p| p.requests[0].headers = vec![("x".into(), "v".repeat(8192)); 33]).unwrap_err(),
        ContractError::TooManyPlanHeaders(33)
    );
    assert_eq!(
        ContractError::TooManyPlanHeaders(33).to_string(),
        "a planned request has too many headers: 33 (at most 32)"
    );
    assert_eq!(
        ContractError::PlanHeadersTooLarge.to_string(),
        "a planned request's headers are larger than 8 KiB, names and values together"
    );
}

/// One change to a plan, and its name.
type Change = (&'static str, fn(&mut ActionPlan));

#[test]
fn two_plans_send_the_same_only_with_the_same_requests_and_source_version() {
    let a = plan(1);
    let mut b = a.clone();
    b.summary = "other words".into();
    b.details.clear();
    assert!(a.sends_the_same(&b) && b.sends_the_same(&a));
    let changes: [Change; 6] = [
        ("header", |p| {
            p.requests[0].headers[0].1 = "text/plain".into()
        }),
        ("body", |p| p.requests[0].body = Some(b"{}".to_vec())),
        ("method", |p| p.requests[0].method = HttpMethod::Patch),
        ("url", |p| p.requests[0].url.push_str("?page=2")),
        ("auth", |p| {
            p.requests[0].auth = Some(Auth::Bearer {
                secret: "other".into(),
            })
        }),
        ("source_version", |p| p.source_version = None),
    ];
    for (change, apply) in changes {
        let mut changed = a.clone();
        apply(&mut changed);
        assert!(!a.sends_the_same(&changed), "{change}");
    }
    // A request more is not the same either.
    assert!(!plan(1).sends_the_same(&plan(2)));
}

#[test]
fn an_outcomes_url_is_given_only_as_a_bounded_web_address() {
    assert_eq!(
        outcome(Some("https://github.com/o/r/issues/7")).web_url(),
        Some("https://github.com/o/r/issues/7")
    );
    assert_eq!(outcome(None).web_url(), None);
    let base = "https://a.example/";
    let longest = format!("{base}{}", "x".repeat(4096 - base.len()));
    assert_eq!(outcome(Some(&longest)).web_url(), Some(longest.as_str()));
    let too_long = format!("https://a.example/{}", "x".repeat(4096));
    for bad in [
        "javascript:alert(1)",
        "/relative",
        "https://a.example/ b",
        "https://a.example/\n",
        too_long.as_str(),
        // A user name or a password: it reads as one host and leads to
        // another.
        "https://good.example@other.example/",
        "https://user:pa55@a.example/",
        "https://:pa55@a.example/",
    ] {
        assert_eq!(outcome(Some(bad)).web_url(), None, "{bad}");
        assert_eq!(outcome(Some(bad)).kept_url(), None, "{bad}");
    }
}

#[test]
fn an_outcomes_url_is_kept_as_a_parser_writes_it() {
    // A direction-changing and a zero-width character in the path and the
    // query: percent-encoded, never raw.
    let kept = outcome(Some("https://a.example/a\u{202e}b?q=\u{200b}x"))
        .kept_url()
        .unwrap();
    assert_eq!(kept, "https://a.example/a%E2%80%AEb?q=%E2%80%8Bx");
    assert_eq!(
        outcome(Some("https://github.com/o/r/issues/7")).kept_url(),
        Some("https://github.com/o/r/issues/7".into())
    );
    // Whatever `web_url` refuses, and one longer than 4 KiB once encoded.
    assert_eq!(outcome(Some("javascript:alert(1)")).kept_url(), None);
    assert_eq!(outcome(None).kept_url(), None);
    let base = "https://a.example/";
    let encoded_long = format!("{base}{}", "\u{200b}".repeat((4096 - base.len()) / 3));
    assert!(outcome(Some(&encoded_long)).web_url().is_some());
    assert_eq!(outcome(Some(&encoded_long)).kept_url(), None);
}

#[test]
fn a_plugin_error_from_an_action_reads_as_its_kind() {
    assert_eq!(
        PluginError::Refused {
            message: "the issue is locked".into()
        }
        .to_string(),
        "refused: the issue is locked"
    );
    assert_eq!(
        PluginError::Conflict {
            message: "the issue was closed".into()
        }
        .to_string(),
        "conflict: the issue was closed"
    );
    assert_eq!(NO_ACTIONS, "this plugin carries out no actions");
}
