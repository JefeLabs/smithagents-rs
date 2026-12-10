use std::collections::HashSet;

use serde_json::json;
use smithagents_plugin_protocol::*;

/// The smallest valid manifest, for a test to add resources to.
fn base() -> String {
    "id = \"typed\"\nname = \"Typed\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n"
        .to_owned()
}

/// A `[[resources]]` table; `extra` is more of the table's own keys.
fn resource(kind: &str, extra: &str) -> String {
    format!(
        "\n[[resources]]\nkind = \"{kind}\"\nlabel = \"{kind}\"\ninterval_secs = 300\n{extra}\n"
    )
}

/// A field of the resource above it; `extra` is more of the field's own keys.
fn field(key: &str, ty: &str, extra: &str) -> String {
    format!(
        "\n[[resources.fields]]\nkey = \"{key}\"\nlabel = \"{key}\"\ntype = \"{ty}\"\n{extra}\n"
    )
}

fn base_with_one_resource() -> String {
    base() + &resource("issue", "")
}

/// A resource `issue` whose one field `f` has `body` after its key and label.
fn resource_with_field_body(body: &str) -> String {
    resource("issue", "") + "\n[[resources.fields]]\nkey = \"f\"\nlabel = \"F\"\n" + body + "\n"
}

/// A shape, a role and a category this build does not know.
fn manifest_with_unknown_vocabulary() -> String {
    base()
        + &resource("issue", "shape = \"galaxy\"")
        + &field("plain", "text", "role = \"mood\"")
        + &field(
            "state",
            "enum",
            "values = [{ value = \"later\", label = \"Later\", category = \"someday\" }]",
        )
}

fn refusal(text: &str) -> ManifestError {
    Manifest::parse(text).unwrap_err()
}

const ISSUE: &str = r#"
[[resources]]
kind = "repository"
label = "Repositories"
interval_secs = 3600

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "todo" },
  { value = "completed", label = "Completed", category = "done" },
]

[[resources.fields]]
key = "repository"
label = "Repository"
type = "ref"
to = "repository"
parent = true
"#;

#[test]
fn a_typed_resource_parses_and_implied_fields_become_filterable() {
    let m = Manifest::parse(&(base() + ISSUE)).unwrap();
    let issue = m.resource("issue").unwrap();
    assert_eq!(issue.shape.as_deref(), Some("ticket"));
    let status = issue.field("status").unwrap();
    assert_eq!(status.ty, FieldType::Enum);
    assert!(status.filterable, "the status role implies filterable");
    assert!(!status.sortable);
    assert_eq!(status.values[0].tone, Some(Tone::Ok));
    assert_eq!(status.values[0].category.as_deref(), Some("todo"));
    assert_eq!(status.values[1].tone, None);
    assert!(
        issue.parent_field().unwrap().filterable,
        "so does a parent ref"
    );
    assert_eq!(
        issue.parent_field().unwrap().to.as_deref(),
        Some("repository")
    );
    assert_eq!(issue.role_field(Role::Status).unwrap().key, "status");
    assert!(issue.role_field(Role::Labels).is_none());
    assert!(issue.field("nope").is_none());
    assert!(m.resource("nope").is_none());
    assert!(m.notes().is_empty());

    let repository = m.resource("repository").unwrap();
    assert!(repository.parent_field().is_none());
}

#[test]
fn a_health_field_is_filterable_whether_or_not_it_says_so() {
    let text = base()
        + &resource("check", "shape = \"monitor\"")
        + &field("health", "enum", "role = \"health\"")
        + &field("other", "enum", "");
    let m = Manifest::parse(&text).unwrap();
    let check = m.resource("check").unwrap();
    assert!(check.field("health").unwrap().filterable);
    assert!(
        !check.field("other").unwrap().filterable,
        "no role, no implied filter"
    );
}

#[test]
fn a_field_is_indexed_when_it_sorts_or_filters() {
    let text = base()
        + &resource("issue", "")
        + &field("plain", "text", "")
        + &field("sorts", "number", "sortable = true")
        + &field("filters", "text", "filterable = true")
        + &field("status", "enum", "role = \"status\"");
    let m = Manifest::parse(&text).unwrap();
    let issue = m.resource("issue").unwrap();
    assert!(!issue.field("plain").unwrap().indexed());
    assert!(issue.field("sorts").unwrap().indexed());
    assert!(issue.field("filters").unwrap().indexed());
    assert!(issue.field("status").unwrap().indexed());
}

#[test]
fn a_field_declared_without_its_options_takes_the_defaults() {
    let m = Manifest::parse(&(base() + &resource("issue", "") + &field("summary", "text", "")))
        .unwrap();
    let f = m.resource("issue").unwrap().field("summary").unwrap();
    let expected: FieldDecl = serde_json::from_value(json!({
        "key": "summary",
        "label": "summary",
        "type": "text",
    }))
    .unwrap();
    assert_eq!(f, &expected);
    assert_eq!(f.role, None);
    assert!(!f.sortable && !f.filterable && !f.parent);
    assert!(f.values.is_empty() && f.to.is_none());
}

#[test]
fn a_resource_without_fields_parses_as_before() {
    let m = Manifest::parse(&base_with_one_resource()).unwrap();
    assert!(m.resources()[0].fields.is_empty() && m.resources()[0].shape.is_none());
    assert!(m.notes().is_empty());
}

#[test]
fn an_unknown_role_shape_or_category_loads_and_is_noted() {
    let m = Manifest::parse(&manifest_with_unknown_vocabulary()).unwrap();
    assert_eq!(m.notes().len(), 3, "{:?}", m.notes());
    assert!(m.notes().iter().any(
        |n| matches!(n, ManifestNote::UnknownShape { resource, shape } if resource == "issue" && shape == "galaxy")
    ));
    assert!(m.notes().iter().any(
        |n| matches!(n, ManifestNote::UnknownRole { resource, field, role } if resource == "issue" && field == "plain" && role == "mood")
    ));
    assert!(m.notes().iter().any(
        |n| matches!(n, ManifestNote::UnknownCategory { resource, field, category } if resource == "issue" && field == "state" && category == "someday")
    ));
    // What the plugin's status reports: one sentence each.
    for note in m.notes() {
        let shown = note.to_string();
        assert!(
            !shown.contains('\n') && shown.contains("\"issue\""),
            "{shown}"
        );
    }
    // The unknown role is ignored: it implies nothing and no field has it.
    let issue = m.resource("issue").unwrap();
    assert!(!issue.field("plain").unwrap().filterable);
}

#[test]
fn an_unknown_role_does_not_satisfy_a_known_shape() {
    // `Status` is not the `status` role: the field loads with a note...
    let state = field("state", "enum", "role = \"Status\"");
    let m = Manifest::parse(&(base() + &resource("issue", "") + &state)).unwrap();
    assert_eq!(
        m.notes(),
        [ManifestNote::UnknownRole {
            resource: "issue".into(),
            field: "state".into(),
            role: "Status".into()
        }]
    );
    // ...and a ticket still lacks the role it needs.
    assert_eq!(
        refusal(&(base() + &resource("issue", "shape = \"ticket\"") + &state)),
        ManifestError::ShapeNeedsRole {
            resource: "issue".into(),
            role: Role::Status
        }
    );
}

#[test]
fn a_category_unknown_on_several_values_of_one_field_is_noted_once() {
    let text = base()
        + &resource("issue", "")
        + &field(
            "state",
            "enum",
            "values = [{ value = \"a\", label = \"A\", category = \"someday\" }, \
                       { value = \"b\", label = \"B\", category = \"someday\" }]",
        );
    assert_eq!(Manifest::parse(&text).unwrap().notes().len(), 1);
}

#[test]
fn an_unknown_type_or_tone_refuses_and_unknown_key_notes() {
    for bad in [
        "type = \"colour\"",
        "type = \"enum\"\nvalues = [{ value = \"a\", label = \"A\", tone = \"pink\" }]",
    ] {
        let text = base() + &resource_with_field_body(bad);
        assert!(
            matches!(Manifest::parse(&text), Err(ManifestError::Toml { .. })),
            "{bad}"
        );
    }
    for (extra, expected_path) in [
        ("type = \"text\"\nwidth = 3", "resources[0].fields[0].width"),
        (
            "type = \"enum\"\nvalues = [{ value = \"a\", label = \"A\", colour = \"red\" }]",
            "resources[0].fields[0].values[0].colour",
        ),
    ] {
        let text = base() + &resource_with_field_body(extra);
        let m = Manifest::parse(&text).unwrap();
        assert!(
            m.notes()
                .iter()
                .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == expected_path)),
            "{extra}: {:?}",
            m.notes()
        );
        assert_eq!(
            Manifest::parse_strict(&text).unwrap_err(),
            ManifestError::UnknownField {
                path: expected_path.into()
            },
            "{extra}"
        );
    }
}

#[test]
fn a_manifest_cannot_write_its_own_notes() {
    let text = base() + "notes = []\n" + &resource("issue", "");
    let m = Manifest::parse(&text).unwrap();
    assert_eq!(
        m.notes(),
        [ManifestNote::UnknownField {
            path: "notes".into()
        }]
    );
    assert_eq!(
        Manifest::parse_strict(&text).unwrap_err(),
        ManifestError::UnknownField {
            path: "notes".into()
        }
    );
}

/// `count` fields named `<prefix><n>` of type `ty` with `extra`.
fn fields(count: usize, prefix: &str, ty: &str, extra: &str) -> String {
    (0..count)
        .map(|n| field(&format!("{prefix}{n}"), ty, extra))
        .collect()
}

/// `values = [...]` with `count` distinct values.
fn enum_values(count: usize) -> String {
    let values: Vec<String> = (0..count)
        .map(|n| format!("{{ value = \"v{n}\", label = \"V{n}\" }}"))
        .collect();
    format!("values = [{}]", values.join(", "))
}

#[test]
fn each_rule_refuses_with_its_own_error() {
    let at = |resource: &str, field: &str| (resource.to_owned(), field.to_owned());
    let issue = |fields: &str| base() + &resource("issue", "") + fields;
    let cases: Vec<(&str, String, ManifestError)> = vec![
        (
            "a key that is not a plain lower-case name",
            issue(&field("Status", "text", "")),
            {
                let (resource, field) = at("issue", "Status");
                ManifestError::BadFieldKey { resource, field }
            },
        ),
        (
            "a key every item already has",
            issue(&field("title", "text", "")),
            {
                let (resource, field) = at("issue", "title");
                ManifestError::ReservedFieldKey { resource, field }
            },
        ),
        (
            "a key twice",
            issue(&(field("status", "text", "") + &field("status", "number", ""))),
            {
                let (resource, field) = at("issue", "status");
                ManifestError::DuplicateField { resource, field }
            },
        ),
        (
            "65 fields",
            issue(&fields(65, "f", "text", "")),
            ManifestError::TooManyFields {
                resource: "issue".into(),
            },
        ),
        (
            "9 sortable fields",
            issue(&fields(9, "n", "number", "sortable = true")),
            ManifestError::TooManySortable {
                resource: "issue".into(),
            },
        ),
        (
            "8 filterable fields and a status that never said filterable",
            issue(
                &(fields(8, "t", "text", "filterable = true")
                    + &field("status", "enum", "role = \"status\"")),
            ),
            ManifestError::TooManyFilterable {
                resource: "issue".into(),
            },
        ),
        (
            "8 filterable fields and a parent ref that never said filterable",
            base()
                + &resource("repository", "")
                + &resource("issue", "")
                + &fields(8, "t", "text", "filterable = true")
                + &field("repository", "ref", "to = \"repository\"\nparent = true"),
            ManifestError::TooManyFilterable {
                resource: "issue".into(),
            },
        ),
        (
            "a sortable tags field",
            issue(&field("labels", "tags", "sortable = true")),
            {
                let (resource, field) = at("issue", "labels");
                ManifestError::TagsNotSortable { resource, field }
            },
        ),
        (
            "values on a text field",
            issue(&field("summary", "text", &enum_values(1))),
            {
                let (resource, field) = at("issue", "summary");
                ManifestError::ValuesOnlyForEnum { resource, field }
            },
        ),
        (
            "65 enum values",
            issue(&field("status", "enum", &enum_values(65))),
            {
                let (resource, field) = at("issue", "status");
                ManifestError::TooManyEnumValues { resource, field }
            },
        ),
        (
            "an enum value twice",
            issue(&field(
                "status",
                "enum",
                "values = [{ value = \"open\", label = \"Open\" }, { value = \"open\", label = \"Again\" }]",
            )),
            {
                let (resource, field) = at("issue", "status");
                ManifestError::DuplicateEnumValue { resource, field }
            },
        ),
        (
            "a ref without to",
            issue(&field("up", "ref", "")),
            {
                let (resource, field) = at("issue", "up");
                ManifestError::RefNeedsTo { resource, field }
            },
        ),
        (
            "to on a field that is not a ref",
            issue(&field("up", "text", "to = \"issue\"")),
            {
                let (resource, field) = at("issue", "up");
                ManifestError::RefNeedsTo { resource, field }
            },
        ),
        (
            "parent on a field that is not a ref",
            issue(&field("up", "text", "parent = true")),
            {
                let (resource, field) = at("issue", "up");
                ManifestError::RefNeedsTo { resource, field }
            },
        ),
        (
            "a ref to no resource of the plugin",
            issue(&field("up", "ref", "to = \"nowhere\"")),
            {
                let (resource, field) = at("issue", "up");
                ManifestError::UnknownRefResource { resource, field }
            },
        ),
        (
            "two parents",
            base()
                + &resource("repository", "")
                + &resource("issue", "")
                + &field("first", "ref", "to = \"repository\"\nparent = true")
                + &field("second", "ref", "to = \"repository\"\nparent = true"),
            ManifestError::TwoParents {
                resource: "issue".into(),
            },
        ),
        (
            "a -> b -> a",
            base()
                + &resource("a", "")
                + &field("up", "ref", "to = \"b\"\nparent = true")
                + &resource("b", "")
                + &field("up", "ref", "to = \"a\"\nparent = true"),
            ManifestError::ParentCycle {
                resource: "a".into(),
            },
        ),
        (
            "a resource its own parent",
            base() + &resource("a", "") + &field("up", "ref", "to = \"a\"\nparent = true"),
            ManifestError::ParentCycle {
                resource: "a".into(),
            },
        ),
        (
            "c -> a -> b -> a: the error names a resource on the cycle",
            base()
                + &resource("c", "")
                + &field("up", "ref", "to = \"a\"\nparent = true")
                + &resource("a", "")
                + &field("up", "ref", "to = \"b\"\nparent = true")
                + &resource("b", "")
                + &field("up", "ref", "to = \"a\"\nparent = true"),
            ManifestError::ParentCycle {
                resource: "a".into(),
            },
        ),
        (
            "the labels role on a text field",
            issue(&field("labels", "text", "role = \"labels\"")),
            {
                let (resource, field) = at("issue", "labels");
                ManifestError::RoleWrongType { resource, field }
            },
        ),
        (
            "a known role twice",
            issue(
                &(field("body", "text", "role = \"body\"")
                    + &field("description", "text", "role = \"body\"")),
            ),
            {
                let (resource, field) = at("issue", "description");
                ManifestError::DuplicateRole { resource, field }
            },
        ),
        (
            "a ticket with no status field",
            base() + &resource("issue", "shape = \"ticket\"") + &field("summary", "text", ""),
            ManifestError::ShapeNeedsRole {
                resource: "issue".into(),
                role: Role::Status,
            },
        ),
        (
            "a change with no branch field",
            base()
                + &resource("pull", "shape = \"change\"")
                + &field("status", "enum", "role = \"status\"")
                + &field("repository", "text", "role = \"repository\""),
            ManifestError::ShapeNeedsRole {
                resource: "pull".into(),
                role: Role::Branch,
            },
        ),
    ];
    for (name, text, expected) in cases {
        assert_eq!(refusal(&text), expected, "{name}");
    }
}

#[test]
fn every_built_in_field_is_reserved() {
    for key in BUILT_IN_FIELDS {
        let text = base() + &resource("issue", "") + &field(key, "text", "");
        assert_eq!(
            refusal(&text),
            ManifestError::ReservedFieldKey {
                resource: "issue".into(),
                field: key.into()
            },
            "{key}"
        );
    }
}

#[test]
fn the_limits_are_inclusive() {
    let issue = |fields: &str| base() + &resource("issue", "") + fields;
    for (name, text) in [
        ("64 fields", issue(&fields(64, "f", "text", ""))),
        (
            "8 sortable",
            issue(&fields(8, "n", "number", "sortable = true")),
        ),
        (
            "8 filterable with a status",
            issue(
                &(fields(7, "t", "text", "filterable = true")
                    + &field("status", "enum", "role = \"status\"")),
            ),
        ),
        (
            "64 enum values",
            issue(&field("status", "enum", &enum_values(64))),
        ),
    ] {
        assert!(Manifest::parse(&text).is_ok(), "{name}");
    }
}

#[test]
fn parents_may_chain_without_a_cycle() {
    // c -> b -> a, and a plain ref back up that is not a parent.
    let text = base()
        + &resource("a", "")
        + &resource("b", "")
        + &field("up", "ref", "to = \"a\"\nparent = true")
        + &resource("c", "")
        + &field("up", "ref", "to = \"b\"\nparent = true")
        + &field("root", "ref", "to = \"a\"")
        + &resource("d", "")
        + &field("other", "ref", "to = \"d\"");
    let m = Manifest::parse(&text).unwrap();
    assert_eq!(m.resource("c").unwrap().parent_field().unwrap().key, "up");
    assert!(
        !m.resource("c").unwrap().field("root").unwrap().filterable,
        "only the parent ref is implied filterable"
    );
}

#[test]
fn a_field_key_is_a_plain_lower_case_name() {
    let longest = "k".repeat(64);
    for key in ["a", "pull_request", "k9", "a__b", "created_at", &longest] {
        assert!(FieldDecl::is_valid_key(key), "{key:?}");
    }
    let long = "k".repeat(65);
    for key in ["", "Status", "1a", "_a", "a-b", "a b", "a.b", "é", &long] {
        assert!(!FieldDecl::is_valid_key(key), "{key:?}");
        let text = base() + &resource("issue", "") + &field(key, "text", "");
        assert_eq!(
            refusal(&text),
            ManifestError::BadFieldKey {
                resource: "issue".into(),
                field: key.into()
            },
            "{key:?}"
        );
    }
}

#[test]
fn field_and_enum_labels_and_values_are_plain_short_text() {
    let too_long = "x".repeat(129);
    for bad in ["", "   ", too_long.as_str(), "two\\nlines", "bell \\u0007"] {
        let label = format!("type = \"text\"\nlabel = \"{bad}\"");
        let text = base()
            + &resource("issue", "")
            + &format!("\n[[resources.fields]]\nkey = \"f\"\n{label}\n");
        assert_eq!(
            refusal(&text),
            ManifestError::BadText {
                field: "resource \"issue\" field \"f\" label".into(),
                max: 128
            },
            "field label {bad:?}"
        );
        let value = format!(
            "type = \"enum\"\nvalues = [{{ value = \"ok\", label = \"Ok\" }}, {{ value = \"{bad}\", label = \"V\" }}]"
        );
        assert_eq!(
            refusal(&(base() + &resource_with_field_body(&value))),
            ManifestError::BadText {
                field: "resource \"issue\" field \"f\" value 2".into(),
                max: 128
            },
            "enum value {bad:?}"
        );
        let value_label =
            format!("type = \"enum\"\nvalues = [{{ value = \"ok\", label = \"{bad}\" }}]");
        assert_eq!(
            refusal(&(base() + &resource_with_field_body(&value_label))),
            ManifestError::BadText {
                field: "resource \"issue\" field \"f\" value 1 label".into(),
                max: 128
            },
            "enum value label {bad:?}"
        );
    }
    // The cap itself is fine, counted in characters.
    let at_cap = "é".repeat(128);
    let body =
        format!("type = \"enum\"\nvalues = [{{ value = \"{at_cap}\", label = \"{at_cap}\" }}]");
    Manifest::parse(&(base() + &resource_with_field_body(&body))).unwrap();
}

#[test]
fn every_new_error_has_a_rule_sentence_that_quotes_nothing() {
    let s = || "SECRET-TEXT".to_owned();
    let errors = [
        ManifestError::BadFieldKey {
            resource: s(),
            field: s(),
        },
        ManifestError::ReservedFieldKey {
            resource: s(),
            field: s(),
        },
        ManifestError::DuplicateField {
            resource: s(),
            field: s(),
        },
        ManifestError::TooManyFields { resource: s() },
        ManifestError::TooManySortable { resource: s() },
        ManifestError::TooManyFilterable { resource: s() },
        ManifestError::TagsNotSortable {
            resource: s(),
            field: s(),
        },
        ManifestError::ValuesOnlyForEnum {
            resource: s(),
            field: s(),
        },
        ManifestError::TooManyEnumValues {
            resource: s(),
            field: s(),
        },
        ManifestError::DuplicateEnumValue {
            resource: s(),
            field: s(),
        },
        ManifestError::RefNeedsTo {
            resource: s(),
            field: s(),
        },
        ManifestError::UnknownRefResource {
            resource: s(),
            field: s(),
        },
        ManifestError::TwoParents { resource: s() },
        ManifestError::ParentCycle { resource: s() },
        ManifestError::RoleWrongType {
            resource: s(),
            field: s(),
        },
        ManifestError::DuplicateRole {
            resource: s(),
            field: s(),
        },
        ManifestError::ShapeNeedsRole {
            resource: s(),
            role: Role::Status,
        },
    ];
    for e in &errors {
        assert!(
            e.to_string().contains("SECRET-TEXT"),
            "Display names the resource: {e}"
        );
        let rule = e.rule();
        assert!(!rule.contains("SECRET-TEXT"), "{rule}");
        assert!(!rule.contains('"'), "{rule}");
    }
    let rules: HashSet<&str> = errors.iter().map(ManifestError::rule).collect();
    assert_eq!(rules.len(), errors.len(), "each rule has its own sentence");
}

// ------------------------------------------------------------- vocabulary

#[test]
fn the_vocabulary_is_named_in_snake_case_and_round_trips() {
    let roles: Vec<&str> = Role::ALL.iter().map(|r| r.name()).collect();
    assert_eq!(
        roles,
        [
            "status",
            "health",
            "reference",
            "body",
            "author",
            "assignee",
            "labels",
            "repository",
            "branch",
            "base_branch",
            "worktree",
            "created_at",
            "closed_at",
            "clone_url"
        ]
    );
    let shapes: Vec<&str> = Shape::ALL.iter().map(|s| s.name()).collect();
    assert_eq!(
        shapes,
        ["ticket", "change", "repository", "branch", "monitor"]
    );
    let categories: Vec<&str> = Category::ALL.iter().map(|c| c.name()).collect();
    assert_eq!(categories, ["todo", "doing", "done", "dropped"]);
    let tones: Vec<&str> = Tone::ALL.iter().map(|t| t.name()).collect();
    assert_eq!(tones, ["ok", "warn", "error", "info", "neutral"]);

    for &r in Role::ALL {
        assert_eq!(Role::parse(r.name()), Some(r));
    }
    for &s in Shape::ALL {
        assert_eq!(Shape::parse(s.name()), Some(s));
    }
    for &c in Category::ALL {
        assert_eq!(Category::parse(c.name()), Some(c));
    }
    for &t in Tone::ALL {
        assert_eq!(Tone::parse(t.name()), Some(t));
        // A manifest writes a tone as its name.
        assert_eq!(serde_json::to_value(t).unwrap(), json!(t.name()));
    }
    assert_eq!(Role::parse("Status"), None);
    assert_eq!(Role::parse("base-branch"), None);
    assert_eq!(Shape::parse(""), None);
}

#[test]
fn a_field_type_is_named_as_a_manifest_writes_it() {
    for (ty, name) in [
        (FieldType::Text, "text"),
        (FieldType::Number, "number"),
        (FieldType::Bool, "bool"),
        (FieldType::Datetime, "datetime"),
        (FieldType::Enum, "enum"),
        (FieldType::Tags, "tags"),
        (FieldType::Link, "link"),
        (FieldType::Ref, "ref"),
    ] {
        assert_eq!(ty.name(), name);
        assert_eq!(serde_json::to_value(ty).unwrap(), json!(name));
    }
}

#[test]
fn each_role_takes_the_types_of_the_spec() {
    use FieldType as T;
    let all = [
        T::Text,
        T::Number,
        T::Bool,
        T::Datetime,
        T::Enum,
        T::Tags,
        T::Link,
        T::Ref,
    ];
    let table: [(Role, &[FieldType]); 14] = [
        (Role::Status, &[T::Enum]),
        (Role::Health, &[T::Enum]),
        (Role::Reference, &[T::Text]),
        (Role::Body, &[T::Text]),
        (Role::Author, &[T::Text, T::Tags]),
        (Role::Assignee, &[T::Text, T::Tags]),
        (Role::Labels, &[T::Tags]),
        (Role::Repository, &[T::Text, T::Ref]),
        (Role::Branch, &[T::Text]),
        (Role::BaseBranch, &[T::Text]),
        (Role::Worktree, &[T::Text]),
        (Role::CreatedAt, &[T::Datetime]),
        (Role::ClosedAt, &[T::Datetime]),
        (Role::CloneUrl, &[T::Text]),
    ];
    assert_eq!(table.len(), Role::ALL.len());
    for (role, accepted) in table {
        assert_eq!(role.types(), accepted, "{}", role.name());
        for ty in all {
            assert_eq!(
                role.accepts(ty),
                accepted.contains(&ty),
                "{} {}",
                role.name(),
                ty.name()
            );
        }
    }
}

/// An in-process manifest with one `repos` resource of shape `repository`, its `repository` text
/// field and a field `clone_url` of type `ty` carrying the role `clone_url`.
fn repository_manifest(ty: &str) -> String {
    base()
        + &resource("repos", "shape = \"repository\"")
        + &field("repository", "text", "role = \"repository\"")
        + &field("clone_url", ty, "role = \"clone_url\"")
}

#[test]
fn clone_url_is_an_optional_text_role_of_a_repository() {
    assert_eq!(Role::parse("clone_url"), Some(Role::CloneUrl));
    assert_eq!(Role::CloneUrl.name(), "clone_url");
    assert!(Role::CloneUrl.accepts(FieldType::Text));
    assert!(!Role::CloneUrl.accepts(FieldType::Link));
    assert_eq!(Shape::Repository.needs(), &[Role::Repository]);
    // A repository resource with a `clone_url` text field reads with no note; on a number it is refused
    // as any role on a type it does not take is.
    let with = repository_manifest("text");
    let m = Manifest::parse(&with).unwrap();
    assert!(m.notes().is_empty(), "{:?}", m.notes());
    assert_eq!(
        m.resource("repos")
            .unwrap()
            .role_field(Role::CloneUrl)
            .unwrap()
            .key,
        "clone_url"
    );
    match Manifest::parse(&repository_manifest("number")) {
        Err(ManifestError::RoleWrongType { resource, field }) => {
            assert_eq!((resource.as_str(), field.as_str()), ("repos", "clone_url"));
        }
        other => panic!("a clone_url on a number was not refused as a wrong type: {other:?}"),
    }
}

#[test]
fn each_shape_needs_the_roles_of_the_spec() {
    assert_eq!(Shape::Ticket.needs(), [Role::Status]);
    assert_eq!(
        Shape::Change.needs(),
        [Role::Status, Role::Repository, Role::Branch]
    );
    assert_eq!(Shape::Repository.needs(), [Role::Repository]);
    assert_eq!(Shape::Branch.needs(), [Role::Repository, Role::Branch]);
    assert_eq!(Shape::Monitor.needs(), [Role::Health]);
}

#[test]
fn a_shape_with_every_role_it_needs_loads() {
    let text = base()
        + &resource("repository", "shape = \"repository\"")
        + &field("name", "text", "role = \"repository\"")
        + &resource("pull", "shape = \"change\"")
        + &field("status", "enum", "role = \"status\"")
        + &field(
            "repository",
            "ref",
            "to = \"repository\"\nparent = true\nrole = \"repository\"",
        )
        + &field("branch", "text", "role = \"branch\"")
        + &field("base", "text", "role = \"base_branch\"")
        + &field("author", "tags", "role = \"author\"");
    let m = Manifest::parse(&text).unwrap();
    assert!(m.notes().is_empty());
    let pull = m.resource("pull").unwrap();
    assert_eq!(pull.role_field(Role::Repository).unwrap().key, "repository");
    assert_eq!(pull.role_field(Role::BaseBranch).unwrap().key, "base");
}
