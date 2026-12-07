//! A person's overrides of a plugin's vocabulary: what fits, what is refused,
//! and what a daemon stores about the fields they index.

use smithagents_plugin_protocol::*;

/// What `ResourceDecl::fingerprint` gave the typed fixture's `issue` before this plan: a daemon
/// that stored it must find it unchanged, or every typed resource is listed again at the upgrade.
const ISSUE_FINGERPRINT: &str = r#"[{"key":"comments","type":"number","sortable":true,"filterable":true},{"key":"created_at","type":"datetime","sortable":true,"filterable":true},{"key":"home","type":"link"},{"key":"labels","type":"tags","filterable":true},{"key":"plain","type":"text"},{"key":"private","type":"bool","filterable":true},{"key":"repository","type":"ref","filterable":true,"to":"repository","parent":true},{"key":"status","type":"enum","filterable":true},{"key":"summary","type":"text","filterable":true}]"#;

const HEADER: &str =
    "id = \"inline\"\nname = \"Inline\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n";

fn manifest(text: &str) -> Manifest {
    Manifest::parse(text).unwrap_or_else(|e| panic!("the test manifest is refused: {e}"))
}

fn typed() -> Manifest {
    manifest(include_str!("fixtures/typed.toml"))
}

/// The resource `check`: one `enum` field `phase` with no role, not filterable, listing `running`
/// (no category, no tone) and `phase_values`' more; with `shaped` it is a ticket (a `state` field
/// with the status role); `extra` is more fields.
fn check_toml(shaped: bool, phase_values: &str, extra: &str) -> String {
    let shape = if shaped { "shape = \"ticket\"\n" } else { "" };
    let state = if shaped {
        "\n[[resources.fields]]\nkey = \"state\"\nlabel = \"State\"\ntype = \"enum\"\nrole = \"status\"\nvalues = [{ value = \"open\", label = \"Open\", category = \"todo\" }]\n"
    } else {
        ""
    };
    format!(
        "{HEADER}\n[[resources]]\nkind = \"check\"\nlabel = \"Checks\"\ninterval_secs = 60\n{shape}{state}\n[[resources.fields]]\nkey = \"phase\"\nlabel = \"Phase\"\ntype = \"enum\"\nvalues = [{phase_values}]\n{extra}"
    )
}

fn check_manifest() -> Manifest {
    manifest(&check_toml(
        false,
        r#"{ value = "running", label = "Running" }"#,
        "",
    ))
}

/// The same `check`, a ticket, whose `phase` lists one value with a tone and one without.
fn toned_ticket() -> Manifest {
    manifest(&check_toml(
        true,
        r#"{ value = "running", label = "Running", tone = "warn" }, { value = "idle", label = "Idle" }"#,
        "",
    ))
}

/// The same `check`, a ticket, whose `phase` lists only `idle`, with no tone.
fn untoned_ticket() -> Manifest {
    manifest(&check_toml(
        true,
        r#"{ value = "idle", label = "Idle" }"#,
        "",
    ))
}

/// `check` with `others` more filterable `text` fields next to `phase`.
fn filterable_manifest(others: usize) -> Manifest {
    let extra: String = (1..=others)
        .map(|n| {
            format!(
                "\n[[resources.fields]]\nkey = \"g{n}\"\nlabel = \"G{n}\"\ntype = \"text\"\nfilterable = true\n"
            )
        })
        .collect();
    manifest(&check_toml(
        false,
        r#"{ value = "running", label = "Running" }"#,
        &extra,
    ))
}

fn field(key: &str, label: Option<&str>, ty: Option<&str>, role: Option<&str>) -> FieldOverride {
    FieldOverride {
        key: key.to_owned(),
        label: label.map(str::to_owned),
        ty: ty.map(str::to_owned),
        role: role.map(str::to_owned),
    }
}

/// A new field: a key, a label and a type, and a role if given.
fn new_field(key: &str, label: &str, ty: &str, role: Option<&str>) -> FieldOverride {
    field(key, Some(label), Some(ty), role)
}

/// A role for a field the manifest declares.
fn role_of(key: &str, role: &str) -> FieldOverride {
    field(key, None, None, Some(role))
}

fn value(field: &str, value: &str, category: &str, label: Option<&str>) -> ValueOverride {
    ValueOverride {
        field: field.to_owned(),
        value: value.to_owned(),
        category: category.to_owned(),
        label: label.map(str::to_owned),
    }
}

fn fields(kind: &str, fields: Vec<FieldOverride>) -> Overrides {
    Overrides {
        resources: vec![ResourceOverrides {
            kind: kind.to_owned(),
            fields,
            values: vec![],
        }],
    }
}

fn values(kind: &str, values: Vec<ValueOverride>) -> Overrides {
    Overrides {
        resources: vec![ResourceOverrides {
            kind: kind.to_owned(),
            fields: vec![],
            values,
        }],
    }
}

fn entry(kind: &str) -> ResourceOverrides {
    ResourceOverrides {
        kind: kind.to_owned(),
        ..ResourceOverrides::default()
    }
}

fn field_of<'a>(m: &'a Manifest, kind: &str, key: &str) -> &'a FieldDecl {
    m.resource(kind)
        .and_then(|r| r.field(key))
        .unwrap_or_else(|| panic!("no field {key} of {kind}"))
}

#[test]
fn the_fingerprint_of_the_typed_issue_is_what_daemons_stored_before() {
    let m = typed();
    let issue = m.resource("issue").unwrap();
    assert_eq!(issue.fingerprint(), ISSUE_FINGERPRINT);
    assert_eq!(stored_schema(issue, issue), ISSUE_FINGERPRINT);
    assert_eq!(split_schema(ISSUE_FINGERPRINT), (ISSUE_FINGERPRINT, ""));
}

#[test]
fn an_empty_set_changes_nothing() {
    let m = typed();
    assert_eq!(m.with_overrides(&Overrides::default()), (m.clone(), vec![]));
    assert_eq!(m.check_overrides(&Overrides::default()), Ok(m.clone()));
}

#[test]
fn a_new_field_a_role_and_a_category_are_added() {
    let o = Overrides {
        resources: vec![ResourceOverrides {
            kind: "issue".to_owned(),
            fields: vec![
                new_field("team", "Team", "text", Some("assignee")),
                role_of("summary", "body"),
                role_of("repository", "repository"),
            ],
            values: vec![value(
                "status",
                "triaged-by-robot",
                "doing",
                Some("Triaged"),
            )],
        }],
    };
    let (eff, skipped) = typed().with_overrides(&o);
    assert!(skipped.is_empty(), "{skipped:?}");
    let issue = eff.resource("issue").unwrap();
    let team = field_of(&eff, "issue", "team");
    assert_eq!(
        (team.label.as_str(), team.ty, team.role.as_deref()),
        ("Team", FieldType::Text, Some("assignee"))
    );
    assert!(
        !team.sortable
            && !team.filterable
            && team.values.is_empty()
            && team.to.is_none()
            && !team.parent
    );
    assert_eq!(issue.role_field(Role::Body).unwrap().key, "summary");
    assert_eq!(
        issue.role_field(Role::Repository).unwrap().key,
        "repository"
    );
    let status = issue.role_field(Role::Status).unwrap();
    assert_eq!(status.values.len(), 3);
    let added = &status.values[2];
    assert_eq!(
        (
            added.value.as_str(),
            added.label.as_str(),
            added.tone,
            added.category.as_deref()
        ),
        ("triaged-by-robot", "Triaged", None, Some("doing"))
    );
    // Nothing more is indexed: the schema is the plugin's own.
    assert_eq!(
        stored_schema(typed().resource("issue").unwrap(), issue),
        ISSUE_FINGERPRINT
    );
    // Everything else of the manifest is as it was.
    assert_eq!(eff.views(), typed().views());
    assert_eq!(eff.tools(), typed().tools());
}

#[test]
fn a_health_role_indexes_its_field_and_the_schema_says_so() {
    let o = fields(
        "issue",
        vec![new_field("risk", "Risk", "enum", Some("health"))],
    );
    let eff = typed().check_overrides(&o).unwrap();
    let risk = field_of(&eff, "issue", "risk");
    assert!(risk.filterable && !risk.sortable);
    let overlay = r#"[{"key":"risk","type":"enum","filterable":true}]"#;
    let schema = stored_schema(
        typed().resource("issue").unwrap(),
        eff.resource("issue").unwrap(),
    );
    assert_eq!(schema, format!("{ISSUE_FINGERPRINT}\n{overlay}"));
    assert_eq!(split_schema(&schema), (ISSUE_FINGERPRINT, overlay));
    // Its values carry no tone, so it matches no query by shape: said, not refused.
    assert_eq!(
        typed().override_notes(&eff),
        [r#"resource "issue" field "risk": matches no query by shape: its values carry no tone"#]
    );
    // An unlabelled value is labelled by itself.
    let o = values("issue", vec![value("status", "queued", "doing", None)]);
    let eff = typed().check_overrides(&o).unwrap();
    let status = eff
        .resource("issue")
        .unwrap()
        .role_field(Role::Status)
        .unwrap();
    let queued = status.values.iter().find(|v| v.value == "queued").unwrap();
    assert_eq!(
        (
            queued.label.as_str(),
            queued.tone,
            queued.category.as_deref()
        ),
        ("queued", None, Some("doing"))
    );
    assert!(typed().override_notes(&eff).is_empty());
    // An untyped resource's schema is the overlay alone, after an empty first part.
    let o = fields(
        "repository",
        vec![new_field("stage", "Stage", "enum", Some("status"))],
    );
    let eff = typed().check_overrides(&o).unwrap();
    let schema = stored_schema(
        typed().resource("repository").unwrap(),
        eff.resource("repository").unwrap(),
    );
    assert_eq!(
        schema,
        "\n[{\"key\":\"stage\",\"type\":\"enum\",\"filterable\":true}]"
    );
    assert_eq!(split_schema(&schema).0, "");
}

#[test]
fn a_role_on_an_unindexed_field_of_the_manifest_is_in_the_overlay() {
    let m = check_manifest();
    let o = fields("check", vec![role_of("phase", "health")]);
    let eff = m.check_overrides(&o).unwrap();
    assert_eq!(
        stored_schema(m.resource("check").unwrap(), eff.resource("check").unwrap()),
        format!(
            "{}\n{}",
            m.resource("check").unwrap().fingerprint(),
            r#"[{"key":"phase","type":"enum","filterable":true}]"#
        )
    );
    // `check` has no shape, so no query by shape reaches it whatever its tones: nothing is noted.
    assert!(m.override_notes(&eff).is_empty());
    // On a shaped resource, one listed value with a tone is enough for a query by shape.
    let toned = toned_ticket();
    assert!(toned
        .override_notes(&toned.check_overrides(&o).unwrap())
        .is_empty());
    // A manifest field of a shaped resource none of whose listed values has a tone is noted.
    let untoned = untoned_ticket();
    assert_eq!(
        untoned.override_notes(&untoned.check_overrides(&o).unwrap()),
        [r#"resource "check" field "phase": matches no query by shape: its values carry no tone"#]
    );
}

/// One refusal: the plugin's manifest, the set, and the sentence.
type Case = (Manifest, Overrides, String);

fn case(m: &Manifest, o: Overrides, sentence: &str) -> Case {
    (m.clone(), o, sentence.to_owned())
}

/// The refusals of the resource entries and of the field entries.
fn field_cases() -> Vec<Case> {
    let t = typed();
    let long_label = |k: &str| new_field(k, "Sekrit\u{202e}", "text", None);
    let mut twice = fields("issue", vec![]);
    twice.resources.push(entry("issue"));
    let mut cases = vec![
        case(
            &t,
            Overrides {
                resources: vec![entry("Not A Kind")],
            },
            "resource entry 1: not a resource kind",
        ),
        case(
            &t,
            Overrides {
                resources: vec![entry("gone")],
            },
            r#"resource "gone": the plugin declares no such resource"#,
        ),
        case(&t, twice, r#"resource "issue": listed more than once"#),
        case(
            &t,
            fields(
                "issue",
                vec![new_field("Sekrit Key", "Sekrit", "text", None)],
            ),
            r#"resource "issue" field entry 1: not a field key"#,
        ),
        case(
            &t,
            fields("issue", vec![role_of("title", "body")]),
            r#"resource "issue" field "title": every item has this member, so it is never declared"#,
        ),
        case(
            &t,
            fields(
                "issue",
                vec![
                    new_field("team", "Team", "text", None),
                    new_field("team", "Team", "text", None),
                ],
            ),
            r#"resource "issue" field "team": listed more than once"#,
        ),
        case(
            &t,
            fields(
                "issue",
                vec![field("summary", Some("Sekrit"), None, Some("body"))],
            ),
            r#"resource "issue" field "summary": the manifest declares it, so its label and type stay the manifest's"#,
        ),
        case(
            &t,
            fields("issue", vec![field("summary", None, None, None)]),
            r#"resource "issue" field "summary": the manifest declares it and the entry gives no role"#,
        ),
        case(
            &t,
            fields("issue", vec![role_of("plain", "body")]),
            r#"resource "issue" field "plain": the manifest gives it a role already"#,
        ),
        case(
            &t,
            fields("issue", vec![field("team", Some("Sekrit"), None, None)]),
            r#"resource "issue" field "team": the manifest does not declare it, so it needs a label and a type"#,
        ),
        case(
            &t,
            fields("issue", vec![new_field("team", "Team", "ref", None)]),
            r#"resource "issue" field "team": the type must be text, number, bool, datetime, enum, tags or link"#,
        ),
        case(
            &t,
            fields("issue", vec![long_label("team")]),
            r#"resource "issue" field "team": the label must be 1 to 128 characters, not blank, with no hidden character"#,
        ),
    ];
    cases.extend(role_cases());
    cases
}

/// The refusals about the number of fields and about roles.
fn role_cases() -> Vec<Case> {
    let t = typed();
    let sixty_four: Vec<FieldOverride> = (1..=64)
        .map(|n| new_field(&format!("f{n}"), "F", "text", None))
        .collect();
    vec![
        case(
            &check_manifest(),
            fields("check", sixty_four),
            r#"resource "check" field "f64": the resource would have more than 64 fields"#,
        ),
        case(
            &t,
            fields("issue", vec![role_of("summary", "Sekrit")]),
            r#"resource "issue" field "summary": the role is not one this build knows"#,
        ),
        case(
            &t,
            fields("issue", vec![role_of("home", "body")]),
            r#"resource "issue" field "home": a link field cannot have the role body"#,
        ),
        case(
            &t,
            fields(
                "issue",
                vec![new_field("team", "Team", "enum", Some("status"))],
            ),
            r#"resource "issue" field "team": another field has the role status"#,
        ),
        case(
            &filterable_manifest(8),
            fields("check", vec![role_of("phase", "health")]),
            r#"resource "check" field "phase": a status or health role makes it filterable, and the resource would have more than 8 filterable fields"#,
        ),
    ]
}

/// The refusals of the value entries.
fn value_cases() -> Vec<Case> {
    let t = typed();
    let sixty_three: Vec<ValueOverride> = (1..=63)
        .map(|n| value("status", &format!("v{n}"), "doing", None))
        .collect();
    let words = |text: &str| format!(r#"resource "issue" value entry 1: {text}"#);
    vec![
        case(
            &t,
            values("issue", vec![value("summary", "x", "doing", None)]),
            &words("the field is not an enum field of the resource"),
        ),
        case(
            &t,
            values("issue", vec![value("status", "", "doing", None)]),
            &words("the value must be 1 to 128 characters, not blank, with no hidden character"),
        ),
        case(
            &t,
            values("issue", vec![value("status", "x", "Sekrit", None)]),
            &words("the category is not one this build knows"),
        ),
        case(
            &t,
            values(
                "issue",
                vec![
                    value("status", "x", "doing", None),
                    value("status", "x", "done", None),
                ],
            ),
            r#"resource "issue" value entry 2: the value is listed more than once"#,
        ),
        case(
            &t,
            values("issue", vec![value("status", "open", "doing", None)]),
            &words("the manifest gives this value a category already"),
        ),
        case(
            &check_manifest(),
            values(
                "check",
                vec![value("phase", "running", "doing", Some("Sekrit"))],
            ),
            r#"resource "check" value entry 1: the manifest labels this value already"#,
        ),
        case(
            &t,
            values("issue", vec![value("status", "x", "doing", Some(" "))]),
            &words("the label must be 1 to 128 characters, not blank, with no hidden character"),
        ),
        case(
            &t,
            values("issue", sixty_three),
            r#"resource "issue" value entry 63: the field would have more than 64 values"#,
        ),
    ]
}

#[test]
fn every_refusal_names_the_entry_and_never_its_text() {
    let cases: Vec<Case> = field_cases().into_iter().chain(value_cases()).collect();
    assert_eq!(cases.len(), 25, "one case for each of the 25 refusals");
    for (m, o, sentence) in cases {
        let refused = m.check_overrides(&o).expect_err(&sentence).to_string();
        assert_eq!(refused, sentence);
        assert!(!refused.contains("Sekrit"), "{refused}");
    }
}

#[test]
fn with_overrides_skips_what_does_not_fit_and_keeps_the_rest() {
    let o = Overrides {
        resources: vec![
            ResourceOverrides {
                kind: "gone".to_owned(),
                fields: vec![new_field("team", "Team", "text", None)],
                values: vec![],
            },
            ResourceOverrides {
                kind: "issue".to_owned(),
                fields: vec![
                    role_of("plain", "body"),
                    new_field("team", "Team", "text", None),
                ],
                values: vec![],
            },
        ],
    };
    let (eff, skipped) = typed().with_overrides(&o);
    assert!(eff
        .resource("issue")
        .unwrap()
        .fields
        .iter()
        .any(|f| f.key == "team"));
    assert_eq!(
        skipped.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            r#"resource "gone": the plugin declares no such resource"#,
            r#"resource "issue" field "plain": the manifest gives it a role already"#,
        ]
    );
    assert_eq!(
        typed().check_overrides(&o).unwrap_err().to_string(),
        skipped[0].to_string()
    );
}
