use std::collections::HashSet;

use serde_json::json;
use smithagents_plugin_protocol::*;

/// The smallest valid manifest, for a test to add to. `extra` is more
/// top-level keys, such as the plugin's `icon`.
fn base_with(extra: &str) -> String {
    format!(
        "id = \"typed\"\nname = \"Typed\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n{extra}\n"
    )
}

fn base() -> String {
    base_with("")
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

/// A `[[views]]` table showing `columns`; `extra` is more of its keys.
fn view(id: &str, resource: &str, columns: &[&str], extra: &str) -> String {
    format!(
        "\n[[views]]\nid = \"{id}\"\nresource = \"{resource}\"\ncolumns = {}\n{extra}\n",
        list(columns)
    )
}

/// A `[[tools]]` table labelled with its id; `extra` is more of its keys.
fn tool(id: &str, extra: &str) -> String {
    format!("\n[[tools]]\nid = \"{id}\"\nlabel = \"{id}\"\n{extra}\n")
}

/// `items` as a TOML array of strings (JSON's form of one is also TOML's).
fn list(items: &[&str]) -> String {
    json!(items).to_string()
}

fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!("fixtures/typed.toml")).unwrap()
}

fn refusal(text: &str) -> ManifestError {
    Manifest::parse(text).unwrap_err()
}

fn parses(text: &str) {
    if let Err(e) = Manifest::parse(text) {
        panic!("refused with {e:?}:\n{text}");
    }
}

/// A sort as a manifest gives it. The declarations can gain fields, so code
/// outside the crate reads one rather than writing it out.
fn sort(by: &str, dir: &str) -> SortDecl {
    serde_json::from_value(json!({ "by": by, "dir": dir })).unwrap()
}

/// The spec's GitHub-shaped manifest: `repository`, `branch` (whose parent
/// is a repository) and `pull_request` (a status enum and a sortable
/// number), with three tools and two views.
fn github_like() -> String {
    base_with("icon = { file = \"icons/plugin.svg\" }")
        + r#"
[[resources]]
kind = "repository"
label = "Repositories"
interval_secs = 3600

[[resources.fields]]
key = "default_branch"
label = "Default branch"
type = "text"

[[resources]]
kind = "branch"
label = "Branches"
interval_secs = 600

[[resources.fields]]
key = "repository"
label = "Repository"
type = "ref"
to = "repository"
parent = true

[[resources.fields]]
key = "protected"
label = "Protected"
type = "bool"
filterable = true

[[resources]]
kind = "pull_request"
label = "Pull requests"
interval_secs = 300

[[resources.fields]]
key = "reference"
label = "Reference"
type = "text"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "doing" },
  { value = "merged", label = "Merged", tone = "info", category = "done" },
]

[[resources.fields]]
key = "author"
label = "Author"
type = "text"

[[resources.fields]]
key = "comments"
label = "Comments"
type = "number"
sortable = true

[[resources.fields]]
key = "repository"
label = "Repository"
type = "ref"
to = "repository"
parent = true

[[tools]]
id = "pulls"
label = "Pull requests"
icon = "git-pull-request"
view = "pulls"

[[tools]]
id = "repos"
label = "Repositories"
icon = "git-branch"
placement = "right"
view = "repos"

[[tools]]
id = "branches"
label = "Branches"
resource = "branch"

[[views]]
id = "pulls"
resource = "pull_request"
columns = ["reference", "title", "status", "author", "comments", "updated_at"]
sort = { by = "updated_at" }
filters = ["status", "repository"]
where = { status = ["open"] }

[[views]]
id = "repos"
resource = "repository"
columns = ["title", "default_branch", "updated_at"]
children = { resource = "branch", columns = ["title", "protected", "updated_at"], sort = { by = "title", dir = "asc" } }
"#
}

#[test]
fn the_specs_github_shaped_manifest_parses() {
    let m = Manifest::parse(&github_like()).unwrap();
    assert_eq!(
        m.icon(),
        Some(&IconDecl::File {
            file: "icons/plugin.svg".into()
        })
    );
    assert_eq!(m.tools().len(), 3);
    let pulls = &m.tools()[0];
    assert_eq!(
        (pulls.id.as_str(), pulls.placement),
        ("pulls", Placement::Bottom)
    );
    assert_eq!(pulls.label, "Pull requests");
    assert_eq!(pulls.icon, Some(IconDecl::Name("git-pull-request".into())));
    let view = m.tool_view(pulls).unwrap();
    assert_eq!(view.id, "pulls");
    assert_eq!(view.resource, "pull_request");
    assert_eq!(view.sort, Some(sort("updated_at", "desc")));
    assert_eq!(
        view.sort.as_ref().unwrap().dir,
        SortDir::Desc,
        "the default"
    );
    assert_eq!(view.filters, ["status", "repository"]);
    assert_eq!(view.filter, Some(json!({ "status": ["open"] })));
    assert!(view.children.is_none());

    assert_eq!(m.tools()[1].placement, Placement::Right);
    let repos = m.views().iter().find(|v| v.id == "repos").unwrap();
    assert_eq!(m.tool_view(&m.tools()[1]).as_ref(), Some(repos));
    assert_eq!(repos.sort, None, "a view without a sort says so");
    let children = repos.children.as_ref().unwrap();
    assert_eq!(children.resource, "branch");
    assert_eq!(children.columns, ["title", "protected", "updated_at"]);
    assert_eq!(children.sort, Some(sort("title", "asc")));

    assert_eq!(m.tool_view(&m.tools()[2]), m.default_view("branch"));
    assert_eq!(m.icon_files(), vec![(None, "icons/plugin.svg")]);
    assert!(m.notes().is_empty(), "{:?}", m.notes());
}

/// A resource `issue` with 9 declared fields, of which `status` (by its
/// role) and `labels` are filterable, and one tool that names it.
fn nine_field_issue_with_tool_on_resource() -> String {
    let mut text = base()
        + &tool("issues", "resource = \"issue\"")
        + &resource("issue", "")
        + &field("status", "enum", "role = \"status\"")
        + &field("labels", "tags", "filterable = true");
    for key in ["a", "b", "c", "d", "e", "f", "g"] {
        text += &field(key, "text", "");
    }
    text
}

#[test]
fn a_tool_that_names_a_resource_gets_the_default_view() {
    let m = Manifest::parse(&nine_field_issue_with_tool_on_resource()).unwrap();
    let v = m.tool_view(&m.tools()[0]).unwrap();
    assert_eq!(v.id, "issue");
    assert_eq!(v.resource, "issue");
    assert_eq!(v.columns.len(), 8);
    assert_eq!(
        (v.columns[0].as_str(), v.columns[7].as_str()),
        ("title", "updated_at")
    );
    assert_eq!(
        v.columns,
        [
            "title",
            "status",
            "labels",
            "a",
            "b",
            "c",
            "d",
            "updated_at"
        ]
    );
    assert_eq!(
        v.sort,
        Some(sort("updated_at", "desc")),
        "updated_at, newest first"
    );
    assert_eq!(v.filters, vec!["status", "labels"]);
    assert_eq!(v.filter, None, "no preset filter");
    assert!(v.children.is_none());
    assert_eq!(m.default_view("issue").as_ref(), Some(&v));
}

#[test]
fn a_default_view_of_few_fields_shows_them_all() {
    let m = typed_manifest();
    let branch = m.default_view("branch").unwrap();
    assert_eq!(branch.columns, ["title", "repository", "updated_at"]);
    assert_eq!(branch.filters, ["repository"], "a parent filters");

    let repository = m.default_view("repository").unwrap();
    assert_eq!(repository.columns, ["title", "updated_at"]);
    assert!(repository.filters.is_empty());

    assert_eq!(m.default_view("nope"), None);
}

#[test]
fn the_typed_fixture_declares_its_icon_views_and_tools() {
    let m = typed_manifest();
    assert_eq!(
        m.icon(),
        Some(&IconDecl::File {
            file: "icons/plugin.svg".into()
        })
    );
    let ids: Vec<&str> = m.tools().iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["issues", "branches"]);
    assert_eq!(m.tools()[0].icon, None);
    assert_eq!(m.tools()[1].icon, Some(IconDecl::Name("git-branch".into())));
    assert!(m.tools().iter().all(|t| t.placement == Placement::Bottom));

    let issues = m.tool_view(&m.tools()[0]).unwrap();
    assert_eq!(issues, m.views()[0]);
    assert_eq!(
        issues.columns,
        ["title", "status", "labels", "comments", "updated_at"]
    );
    assert_eq!(issues.filters, ["status", "labels"]);
    assert_eq!(
        m.tool_view(&m.tools()[1]).unwrap().columns,
        ["title", "repository", "updated_at"]
    );
    assert_eq!(m.icon_files(), vec![(None, "icons/plugin.svg")]);
    assert_eq!(m.notes().len(), 1, "still only the unknown role");
}

#[test]
fn icon_files_lists_the_plugins_then_each_tools_in_order() {
    let text = base_with("icon = { file = \"icons/plugin.svg\" }")
        + &resource("issue", "")
        + &tool(
            "a",
            "resource = \"issue\"\nicon = { file = \"icons/a.svg\" }",
        )
        + &tool("b", "resource = \"issue\"\nicon = \"circle-dot\"")
        + &tool("c", "resource = \"issue\"")
        + &tool("d", "resource = \"issue\"\nicon = { file = \"d.svg\" }");
    let m = Manifest::parse(&text).unwrap();
    assert_eq!(
        m.icon_files(),
        vec![
            (None, "icons/plugin.svg"),
            (Some("a"), "icons/a.svg"),
            (Some("d"), "d.svg"),
        ]
    );

    let named_only = base_with("icon = \"puzzle\"") + &resource("issue", "");
    assert!(Manifest::parse(&named_only)
        .unwrap()
        .icon_files()
        .is_empty());
    assert!(Manifest::parse(&base()).unwrap().icon_files().is_empty());
}

#[test]
fn a_view_or_its_children_without_a_sort_take_the_one_default() {
    let m = Manifest::parse(
        &(base()
            + &resource("repository", "")
            + &resource("branch", "")
            + &field("repository", "ref", "to = \"repository\"\nparent = true")
            + &view(
                "repos",
                "repository",
                &["title"],
                "children = { resource = \"branch\", columns = [\"title\"] }",
            )),
    )
    .unwrap();
    let repos = &m.views()[0];
    let children = repos.children.as_ref().unwrap();
    assert_eq!((&repos.sort, &children.sort), (&None, &None));
    assert_eq!(SortDecl::default(), sort("updated_at", "desc"));
    assert_eq!(repos.sort_or_default(), SortDecl::default());
    assert_eq!(children.sort_or_default(), SortDecl::default());
    assert_eq!(
        m.default_view("branch").unwrap().sort,
        Some(SortDecl::default())
    );

    // A declared sort is kept.
    let m = Manifest::parse(&github_like()).unwrap();
    let pulls = m.views().iter().find(|v| v.id == "pulls").unwrap();
    assert_eq!(pulls.sort_or_default(), sort("updated_at", "desc"));
    let repos = m.views().iter().find(|v| v.id == "repos").unwrap();
    let children = repos.children.as_ref().unwrap();
    assert_eq!(children.sort_or_default(), sort("title", "asc"));
    assert_eq!((SortDir::Asc.name(), SortDir::Desc.name()), ("asc", "desc"));
}

#[test]
fn a_manifest_without_tools_or_views_parses_as_before() {
    let m = Manifest::parse(&(base() + &resource("issue", ""))).unwrap();
    assert_eq!(m.icon(), None);
    assert!(m.tools().is_empty() && m.views().is_empty());
}

#[test]
fn a_placement_is_bottom_or_right() {
    let with = |placement: &str| {
        base()
            + &resource("issue", "")
            + &tool(
                "t",
                &format!("resource = \"issue\"\nplacement = \"{placement}\""),
            )
    };
    let placed = |placement| Manifest::parse(&with(placement)).unwrap().tools()[0].placement;
    assert_eq!(placed("bottom"), Placement::Bottom);
    assert_eq!(placed("right"), Placement::Right);
    assert_eq!(Placement::default(), Placement::Bottom);
    assert!(matches!(refusal(&with("left")), ManifestError::Toml { .. }));
    for placement in [Placement::Bottom, Placement::Right] {
        assert_eq!(
            serde_json::to_value(placement).unwrap(),
            json!(placement.name())
        );
    }
}

#[test]
fn unknown_keys_are_refused_in_tools_views_sorts_children_and_icons() {
    let tail = |tool_extra: &str, view_extra: &str| {
        base()
            + &resource("repository", "")
            + &resource("branch", "")
            + &field("repository", "ref", "to = \"repository\"\nparent = true")
            + &tool("t", &format!("view = \"v\"\n{tool_extra}"))
            + &view("v", "repository", &["title"], view_extra)
    };
    parses(&tail("", ""));
    // Structural mismatches / unknown enum values / invalid IconDecl still fail TOML parse.
    let toml_err_cases = [
        tail("icon = { file = \"a.svg\", name = \"git-branch\" }", ""),
        tail("icon = { name = \"git-branch\" }", ""),
        tail("icon = 7", ""),
        tail("", "sort = { by = \"title\", dir = \"up\" }"),
        tail("", "children = { resource = \"branch\" }"),
    ];
    for text in toml_err_cases {
        assert!(
            matches!(refusal(&text), ManifestError::Toml { .. }),
            "{text}"
        );
    }
    // Unknown keys are tolerated by `Manifest::parse` with `UnknownField` notes,
    // and rejected by `Manifest::parse_strict`.
    let unknown_key_cases = [
        tail("colour = \"red\"", ""),
        tail("icon = { file = \"a.svg\", colour = \"red\" }", ""),
        tail("", "width = 3"),
        tail("", "sort = { by = \"title\", nulls = \"last\" }"),
        tail(
            "",
            "children = { resource = \"branch\", columns = [\"title\"], x = 1 }",
        ),
    ];
    for text in unknown_key_cases {
        let m = Manifest::parse(&text).unwrap();
        assert!(
            m.notes()
                .iter()
                .any(|n| matches!(n, ManifestNote::UnknownField { .. })),
            "{text}"
        );
        assert!(
            matches!(
                Manifest::parse_strict(&text),
                Err(ManifestError::UnknownField { .. })
            ),
            "{text}"
        );
    }
    let without_columns = base()
        + &resource("repository", "")
        + "\n[[views]]\nid = \"v\"\nresource = \"repository\"\n";
    assert!(matches!(
        refusal(&without_columns),
        ManifestError::Toml { .. }
    ));
}

#[test]
fn a_tools_table_written_for_commands_is_refused() {
    let text = base() + "[[tools]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";
    assert!(matches!(
        Manifest::parse(&text),
        Err(ManifestError::Toml { .. })
    ));
}

/// Three resources for views and tools to name: `repository`; `branch`,
/// whose parent is a repository; and `issue`, with no parent, where only
/// `created_at` sorts and `status` (by its role) and `labels` filter.
fn resources() -> String {
    resource("repository", "")
        + &field("default_branch", "text", "")
        + &resource("branch", "")
        + &field("repository", "ref", "to = \"repository\"\nparent = true")
        + &field("protected", "bool", "")
        + &resource("issue", "")
        + &field("status", "enum", "role = \"status\"")
        + &field("comments", "number", "")
        + &field("labels", "tags", "filterable = true")
        + &field("created_at", "datetime", "sortable = true")
}

/// The resources above, then `tail`: views and tools.
fn with(tail: &str) -> String {
    base() + &resources() + tail
}

/// The resources above with the plugin's own icon, written as TOML.
fn with_plugin_icon(icon: &str) -> String {
    base_with(&format!("icon = {icon}")) + &resources()
}

fn at_view(id: &str) -> String {
    format!("view {id:?}")
}

fn at_children(id: &str) -> String {
    format!("view {id:?} children")
}

/// A preset on the issue's `labels` whose compact JSON is `bytes` long:
/// values of `x`, at most 128 characters each.
fn labels_preset(bytes: usize) -> String {
    // `{"labels":[...]}`, each value quoted, a comma between two.
    let mut room = bytes - r#"{"labels":[]}"#.len();
    let mut values: Vec<String> = Vec::new();
    while room > 0 {
        let quotes_and_comma = if values.is_empty() { 2 } else { 3 };
        let len = (room - quotes_and_comma).min(128);
        values.push("x".repeat(len));
        room -= len + quotes_and_comma;
    }
    assert_eq!(json!({ "labels": values }).to_string().len(), bytes);
    format!("where = {{ labels = {} }}", json!(values))
}

#[test]
fn each_rule_refuses_with_its_own_error() {
    use ManifestError as E;
    let on_issue = "resource = \"issue\"";
    let mut seen: Vec<ManifestError> = Vec::new();
    let mut refused = |text: String| {
        let e = refusal(&text);
        seen.push(e.clone());
        e
    };

    // Ids, and how many.
    for id in [
        "Pulls",
        "1pulls",
        "pulls-",
        "pull--requests",
        "",
        &"a".repeat(33),
    ] {
        assert_eq!(refused(with(&tool(id, on_issue))), E::BadToolId(id.into()));
        assert_eq!(
            refused(with(&view(id, "issue", &["title"], ""))),
            E::BadViewId(id.into())
        );
    }
    for id in ["a", "pull-requests-2", &"a".repeat(32)] {
        parses(&with(&tool(id, on_issue)));
        parses(&with(&view(id, "issue", &["title"], "")));
    }
    assert_eq!(
        refused(with(&(tool("a", on_issue) + &tool("a", on_issue)))),
        E::DuplicateToolId("a".into())
    );
    let v = view("v", "issue", &["title"], "");
    assert_eq!(
        refused(with(&(v.clone() + &v))),
        E::DuplicateView("v".into())
    );
    let tools = |n: usize| -> String { (0..n).map(|i| tool(&format!("t{i}"), on_issue)).collect() };
    parses(&with(&tools(16)));
    assert_eq!(refused(with(&tools(17))), E::TooManyTools);
    let views = |n: usize| -> String {
        (0..n)
            .map(|i| view(&format!("v{i}"), "issue", &["title"], ""))
            .collect()
    };
    parses(&with(&views(32)));
    assert_eq!(refused(with(&views(33))), E::TooManyViews);

    // What a tool opens.
    assert_eq!(
        refused(with(
            &(tool("t", "view = \"v\"\nresource = \"issue\"") + &v)
        )),
        E::ToolNeedsOneTarget("t".into())
    );
    assert_eq!(
        refused(with(&tool("t", ""))),
        E::ToolNeedsOneTarget("t".into())
    );
    assert_eq!(
        refused(with(&tool("t", "view = \"nope\""))),
        E::UnknownView {
            tool: "t".into(),
            view: "nope".into()
        }
    );
    assert_eq!(
        refused(with(&tool("t", "resource = \"nope\""))),
        E::UnknownViewResource {
            at: "tool \"t\"".into(),
            resource: "nope".into()
        }
    );
    assert_eq!(
        refused(with(&view("v", "nope", &["title"], ""))),
        E::UnknownViewResource {
            at: at_view("v"),
            resource: "nope".into()
        }
    );
    assert_eq!(
        refused(with(&view(
            "v",
            "repository",
            &["title"],
            "children = { resource = \"nope\", columns = [\"title\"] }"
        ))),
        E::UnknownViewResource {
            at: at_children("v"),
            resource: "nope".into()
        }
    );
    let blank_label = "\n[[tools]]\nid = \"t\"\nlabel = \" \"\nview = \"v\"\n";
    assert_eq!(
        refused(with(&(blank_label.to_owned() + &v))),
        E::BadText {
            field: "tool \"t\" label".into(),
            max: 128
        }
    );

    // Icons.
    assert_eq!(
        refused(with(&tool(
            "t",
            "resource = \"issue\"\nicon = \"Git Branch\""
        ))),
        E::BadIcon {
            tool: Some("t".into())
        }
    );
    assert_eq!(
        refused(with(&tool(
            "t",
            "resource = \"issue\"\nicon = { file = \"../x.svg\" }"
        ))),
        E::BadIcon {
            tool: Some("t".into())
        }
    );
    assert_eq!(
        refused(with_plugin_icon("{ file = \"../x.svg\" }")),
        E::BadIcon { tool: None }
    );
    let long_name = "a".repeat(65);
    for name in ["Git Branch", "git_branch", "1git", "-git", "", &long_name] {
        assert_eq!(
            refused(with_plugin_icon(&format!("'{name}'"))),
            E::BadIcon { tool: None },
            "{name}"
        );
    }
    for name in ["git-branch", "a", "arrow-up-1-0", &"a".repeat(64)] {
        parses(&with_plugin_icon(&format!("'{name}'")));
    }
    let long_part = "a".repeat(61) + ".svg";
    let long_path = "a".repeat(64) + "/" + &"b".repeat(60) + ".svg";
    for file in [
        "../x.svg",
        "icons/../x.svg",
        "./x.svg",
        "/x.svg",
        ".x.svg",
        ".svg",
        "icons/.hidden/x.svg",
        "icons//x.svg",
        "a/b/c/d.svg",
        "x.png",
        "x.SVG",
        "x.svg/",
        r"icons\x.svg",
        "a b.svg",
        "icöns/x.svg",
        "",
        &long_part,
        &long_path,
    ] {
        assert_eq!(
            refused(with_plugin_icon(&format!("{{ file = '{file}' }}"))),
            E::BadIcon { tool: None },
            "{file}"
        );
    }
    let longest_part = "a".repeat(60) + ".svg";
    let longest_path = "a".repeat(64) + "/" + &"b".repeat(59) + ".svg";
    for file in [
        "plugin.svg",
        "icons/plugin.svg",
        "a/b/c.svg",
        "icons/git-branch_2.v1.svg",
        &longest_part,
        &longest_path,
    ] {
        parses(&with_plugin_icon(&format!("{{ file = '{file}' }}")));
    }

    // Columns.
    assert_eq!(
        refused(with(&view("v", "issue", &[], ""))),
        E::NoColumns { at: at_view("v") }
    );
    assert_eq!(
        refused(with(&view(
            "v",
            "repository",
            &["title"],
            "children = { resource = \"branch\", columns = [] }"
        ))),
        E::NoColumns {
            at: at_children("v")
        }
    );
    let wide = |columns: &[&str], children: &[&str]| {
        let mut text = base()
            + &resource("repository", "")
            + &resource("wide", "")
            + &field("repository", "ref", "to = \"repository\"\nparent = true");
        for i in 0..16 {
            text += &field(&format!("f{i}"), "text", "");
        }
        text + &view("w", "wide", columns, "")
            + &view(
                "r",
                "repository",
                &["title"],
                &format!(
                    "children = {{ resource = \"wide\", columns = {} }}",
                    list(children)
                ),
            )
    };
    let sixteen: Vec<String> = (0..16).map(|i| format!("f{i}")).collect();
    let sixteen: Vec<&str> = sixteen.iter().map(String::as_str).collect();
    let seventeen: Vec<&str> = ["title"]
        .into_iter()
        .chain(sixteen.iter().copied())
        .collect();
    parses(&wide(&sixteen, &sixteen));
    assert_eq!(
        refused(wide(&seventeen, &sixteen)),
        E::TooManyColumns { at: at_view("w") }
    );
    assert_eq!(
        refused(wide(&sixteen, &seventeen)),
        E::TooManyColumns {
            at: at_children("r")
        }
    );
    for column in ["nope", "id", "Title"] {
        assert_eq!(
            refused(with(&view("v", "issue", &["title", column], ""))),
            E::UnknownColumn {
                at: at_view("v"),
                column: column.into()
            }
        );
    }
    assert_eq!(
        refused(with(&view(
            "v",
            "repository",
            &["title"],
            "children = { resource = \"branch\", columns = [\"default_branch\"] }"
        ))),
        E::UnknownColumn {
            at: at_children("v"),
            column: "default_branch".into()
        },
        "a column of the parent is not one of the children's"
    );
    assert_eq!(
        refused(with(&view("v", "issue", &["title", "status", "title"], ""))),
        E::DuplicateViewEntry {
            at: at_view("v"),
            list: "columns",
            key: "title".into()
        }
    );
    assert_eq!(
        refused(with(&view(
            "v",
            "repository",
            &["title"],
            "children = { resource = \"branch\", columns = [\"protected\", \"title\", \"protected\"] }"
        ))),
        E::DuplicateViewEntry {
            at: at_children("v"),
            list: "columns",
            key: "protected".into()
        }
    );
    parses(&with(&view(
        "v",
        "issue",
        &[
            "title",
            "url",
            "updated_at",
            "status",
            "comments",
            "labels",
            "created_at",
        ],
        "",
    )));

    // Sorts.
    for by in ["comments", "labels", "status", "url", "id", "nope"] {
        assert_eq!(
            refused(with(&view(
                "v",
                "issue",
                &["title"],
                &format!("sort = {{ by = \"{by}\" }}")
            ))),
            E::NotSortable {
                at: at_view("v"),
                field: by.into()
            }
        );
    }
    for by in ["title", "updated_at", "created_at"] {
        parses(&with(&view(
            "v",
            "issue",
            &["title"],
            &format!("sort = {{ by = \"{by}\", dir = \"asc\" }}"),
        )));
    }
    assert_eq!(
        refused(with(&view(
            "v",
            "repository",
            &["title"],
            "children = { resource = \"branch\", columns = [\"title\"], sort = { by = \"protected\" } }"
        ))),
        E::NotSortable {
            at: at_children("v"),
            field: "protected".into()
        }
    );

    // Filters offered, and the preset one.
    for key in ["comments", "title", "url", "id", "nope"] {
        assert_eq!(
            refused(with(&view(
                "v",
                "issue",
                &["title"],
                &format!("filters = [\"status\", \"{key}\"]")
            ))),
            E::NotFilterable {
                view: "v".into(),
                field: key.into()
            }
        );
    }
    assert_eq!(
        refused(with(&view(
            "v",
            "issue",
            &["title"],
            "filters = [\"status\", \"labels\", \"status\"]"
        ))),
        E::DuplicateViewEntry {
            at: at_view("v"),
            list: "filters",
            key: "status".into()
        }
    );
    parses(&with(&view(
        "v",
        "issue",
        &["title"],
        "filters = [\"status\", \"labels\", \"updated_at\"]",
    )));
    parses(&with(&view(
        "v",
        "branch",
        &["title"],
        "filters = [\"repository\"]",
    )));
    assert!(matches!(
        refused(with(&view("v", "issue", &["title"], "where = { status = \"open\" }"))),
        E::BadFilter { view, error: FilterError::WrongCondition { field, .. } }
            if view == "v" && field == "status"
    ));
    assert_eq!(
        refused(with(&view(
            "v",
            "issue",
            &["title"],
            "where = { comments = { min = 1 } }"
        ))),
        E::BadFilter {
            view: "v".into(),
            error: FilterError::NotFilterable("comments".into())
        }
    );
    assert_eq!(
        refused(with(&view("v", "issue", &["title"], "where = \"open\""))),
        E::BadFilter {
            view: "v".into(),
            error: FilterError::NotAnObject
        }
    );
    parses(&with(&view(
        "v",
        "issue",
        &["title"],
        "where = { status = [\"open\"], updated_at = { newer_than = \"3d\" } }",
    )));
    // A preset's text may be shown, as a label is: none blank, and none
    // with a hidden character (`text::hidden`: a control, a line separator,
    // a direction character, one that draws nothing, and the rest).
    for (resource, preset) in [
        ("issue", r#"where = { status = ["open\u0007"] }"#),
        ("issue", r#"where = { labels = ["ui", "b\u202Eug"] }"#),
        ("issue", r#"where = { labels = ["  "] }"#),
        ("branch", r#"where = { repository = "r1\u2028" }"#),
    ] {
        assert_eq!(
            refused(with(&view("v", resource, &["title"], preset))),
            E::BadFilterText { view: "v".into() },
            "{preset}"
        );
    }
    parses(&with(&view(
        "v",
        "issue",
        &["title"],
        r#"where = { status = ["open", "in review"], labels = ["good first issue"] }"#,
    )));
    parses(&with(&view(
        "v",
        "branch",
        &["title"],
        r#"where = { repository = "github.com/octo/alpha" }"#,
    )));
    // A preset is at most what the items route takes as its `filter`.
    parses(&with(&view(
        "v",
        "issue",
        &["title"],
        &labels_preset(MAX_FILTER_BYTES),
    )));
    assert_eq!(
        refused(with(&view(
            "v",
            "issue",
            &["title"],
            &labels_preset(MAX_FILTER_BYTES + 1)
        ))),
        E::FilterTooLong { view: "v".into() }
    );

    // Children.
    for (parent, child) in [("issue", "branch"), ("repository", "issue")] {
        assert_eq!(
            refused(with(&view(
                "v",
                parent,
                &["title"],
                &format!("children = {{ resource = \"{child}\", columns = [\"title\"] }}")
            ))),
            E::NotChildren {
                view: "v".into(),
                resource: child.into()
            }
        );
    }

    // One sentence per rule, and none quotes the file.
    let mut rules = HashSet::new();
    let mut kinds = HashSet::new();
    for e in &seen {
        let rule = e.rule();
        assert!(!rule.contains('"') && !rule.contains("nope"), "{rule}");
        kinds.insert(std::mem::discriminant(e));
        rules.insert(rule);
    }
    assert_eq!(
        kinds.len(),
        21,
        "every rule of the task, BadText, the preset's text, a list's repeat and the preset's size"
    );
    assert_eq!(rules.len(), kinds.len(), "{rules:?}");
}

#[test]
fn a_bad_icon_never_quotes_the_icon() {
    let e = refusal(&with_plugin_icon(
        "{ file = '../secret-from-the-file.svg' }",
    ));
    assert!(!e.to_string().contains("secret"), "{e}");
    let e = refusal(&with(&tool(
        "t",
        "resource = \"issue\"\nicon = 'Secret From The File'",
    )));
    assert!(
        e.to_string().contains("\"t\"") && !e.to_string().contains("Secret"),
        "{e}"
    );
}
