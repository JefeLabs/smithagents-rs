//! The plugin's own `plugin.toml`, and every record the plugin makes held
//! against it: the daemon refuses a whole page when one record does not fit
//! its resource's declared fields.

mod common;
use common::*;
use serde_json::{json, Value};
use smithagents_plugin_protocol::{
    AlertLevel, FieldType, IconDecl, Manifest, ManifestError, MonitorKind, Role, SyncPage,
};

fn manifest() -> Manifest {
    Manifest::parse(include_str!("../plugin.toml")).unwrap()
}

const REPO: &str = "octo/alpha";

/// The first request of a listing of `resource` for `octo/alpha`.
fn first_url(resource: &str) -> String {
    let base = format!("{API}/repos/{REPO}");
    match resource {
        "repository" => base,
        "branch" => format!("{base}/branches?per_page=100"),
        "issue" => format!("{base}/issues?state=all&sort=updated&direction=desc&per_page=100"),
        "pull_request" => {
            format!("{base}/pulls?state=all&sort=updated&direction=desc&per_page=100")
        }
        other => panic!("no such resource {other}"),
    }
}

/// The page the plugin makes of `body` as the first answer for `resource`.
fn page_of(resource: &str, body: Vec<u8>) -> SyncPage {
    let host = Scripted::new().ok(&first_url(resource), body);
    sync(&host, resource, None, settings(&[REPO])).unwrap()
}

/// `n` names of exactly `chars` characters each, two bytes apiece after a
/// two-digit index, so a cut by bytes would show.
fn names(n: usize, chars: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("{i:02}{}", "é".repeat(chars - 2)))
        .collect()
}

fn labels(n: usize, chars: usize) -> Value {
    json!(names(n, chars)
        .into_iter()
        .map(|name| json!({ "name": name }))
        .collect::<Vec<_>>())
}

fn users(n: usize, chars: usize) -> Value {
    json!(names(n, chars)
        .into_iter()
        .map(|login| json!({ "login": login }))
        .collect::<Vec<_>>())
}

/// Issues and pull requests at every limit (number 50: 50 tags of 128
/// characters each) and past it (number 51: 51 tags of 129), and one whose
/// values are all of the wrong kind (number 52).
fn edge_entries(pulls: bool) -> Vec<u8> {
    let at = |n: u64, tags: usize, chars: usize| {
        json!({
            "number": n, "title": format!("edge {n}"),
            "html_url": format!("https://github.com/octo/alpha/issues/{n}"),
            "state": "open", "draft": false, "user": {"login": "dev-a"},
            "labels": labels(tags, chars), "assignees": users(tags, chars),
            "requested_reviewers": users(tags, chars),
            "head": {"ref": "edge"}, "base": {"ref": "main"},
            "comments": 0, "body": "a".repeat(20_000),
            "created_at": "2026-02-01T09:00:00+02:00",
            "updated_at": "2026-02-02T09:00:00Z", "closed_at": null, "merged_at": null,
        })
    };
    let wrong = json!({
        "number": 52, "title": "wrong kinds", "html_url": "not a url",
        "state": {"open": true}, "state_reason": 7, "draft": "yes",
        "user": {"login": 3}, "labels": "bug", "assignees": {"login": "dev-a"},
        "requested_reviewers": [1, null, {"login": ["dev-b"]}],
        "head": "edge", "base": {"ref": null},
        "comments": "many", "body": {"text": "x"},
        "created_at": "yesterday", "closed_at": 1_770_000_000,
        "merged_at": "2026-02-30T00:00:00Z", "updated_at": "2026-02-02T09:00:00Z",
    });
    let mut all = vec![at(50, 50, 128), at(51, 51, 129), wrong];
    if !pulls {
        for e in &mut all {
            e.as_object_mut().unwrap().remove("draft");
        }
    }
    serde_json::to_vec(&all).unwrap()
}

/// A repository whose values are each of the wrong kind or past a limit.
fn edge_repository() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "html_url": "https://github.com/octo/alpha", "description": "d".repeat(5000),
        "private": "yes", "archived": null, "default_branch": {"name": "main"},
        "open_issues_count": "4", "stargazers_count": 1.5e300,
        "pushed_at": "last week", "updated_at": "2026-01-01T00:00:00Z",
        "clone_url": {"href": "https://github.com/octo/alpha.git"},
    }))
    .unwrap()
}

/// `octo/alpha`'s own answer, with GitHub's clone address for it.
fn alpha_with_its_clone_url() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "html_url": "https://github.com/octo/alpha",
        "updated_at": "2026-01-01T00:00:00Z",
        "clone_url": "https://github.com/octo/alpha.git",
    }))
    .unwrap_or_else(|e| panic!("octo/alpha's answer: {e}"))
}

/// Branches whose names sit at the 1 KiB limit and past it, and whose other
/// values are of the wrong kind.
fn edge_branches() -> Vec<u8> {
    serde_json::to_vec(&json!([
        {"name": "b".repeat(1024), "commit": {"sha": "5d4a7e3c9f1b6a8c0e2f4b5d7c9a1e3f6b8d0a2c"}, "protected": true},
        {"name": "c".repeat(1025), "commit": {"sha": "6e5b8f4d0a2c7b9d1f3a5c6e8d0b2f4a7c9e1b3d"}, "protected": true},
        {"name": "wrong-kinds", "commit": {"sha": 7}, "protected": "yes"},
        {"name": "no-commit", "commit": null},
        {"name": 42},
        {"name": ""},
    ]))
    .unwrap()
}

/// One page per fixture file and per edge case, for each of the four
/// resources: repository, branch, issue, pull_request.
fn pages_from_every_fixture() -> Vec<(&'static str, SyncPage)> {
    let mut pages = Vec::new();
    for file in ["repo_widgets.json", "repo_gadgets.json"] {
        pages.push(("repository", page_of("repository", fixture(file))));
    }
    pages.push(("repository", page_of("repository", edge_repository())));
    pages.push((
        "repository",
        page_of("repository", alpha_with_its_clone_url()),
    ));
    for file in [
        "branches_page1.json",
        "branches_page2.json",
        "branches_other.json",
    ] {
        pages.push(("branch", page_of("branch", fixture(file))));
    }
    pages.push(("branch", page_of("branch", edge_branches())));
    for file in [
        "issues_page1.json",
        "issues_page2.json",
        "issues_states.json",
    ] {
        pages.push(("issue", page_of("issue", fixture(file))));
    }
    pages.push(("issue", page_of("issue", edge_entries(false))));
    for file in ["pulls_widgets.json", "pulls_states.json"] {
        pages.push(("pull_request", page_of("pull_request", fixture(file))));
    }
    pages.push(("pull_request", page_of("pull_request", edge_entries(true))));
    pages
}

#[test]
fn the_manifest_parses_with_three_tools_and_no_notes() {
    let m = manifest();
    assert_eq!(
        m.tools().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["pulls", "issues", "repos"]
    );
    assert_eq!(m.notes(), &[]);
    assert_eq!(
        m.resource("pull_request").unwrap().shape.as_deref(),
        Some("change")
    );
    assert_eq!(
        m.resource("branch")
            .unwrap()
            .parent_field()
            .unwrap()
            .to
            .as_deref(),
        Some("repository")
    );
    assert_eq!(
        m.views().iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        ["pulls", "issues", "repos"]
    );
    assert_eq!(m.icon(), Some(&IconDecl::Name("github".into())));
    assert!(m.icon_files().is_empty(), "names only: no icon file ships");
}

#[test]
fn the_manifest_ships_one_monitor_and_it_parses() {
    let m = manifest();
    let monitors = m.monitors();
    assert_eq!(monitors.len(), 1, "{monitors:?}");
    let monitor = &monitors[0];
    // The daemon shows it as `github:review-waiting`.
    assert_eq!(monitor.id, "review-waiting");
    assert_eq!(monitor.resource, "pull_request");
    assert_eq!(monitor.kind, MonitorKind::Each);
    assert_eq!(monitor.level, Some(AlertLevel::Warn));
    // No unknown key: the packer's reading accepts the same text.
    let strict = Manifest::parse_strict(include_str!("../plugin.toml"));
    assert!(strict.is_ok(), "{strict:?}");
    assert_eq!(m.notes(), &[]);
}

#[test]
fn every_record_the_plugin_makes_fits_the_manifest() {
    let m = manifest();
    let mut clone_urls = 0;
    for (kind, page) in pages_from_every_fixture() {
        let decl = m.resource(kind).unwrap();
        assert!(!page.upserts.is_empty(), "{kind}");
        for item in &page.upserts {
            assert_eq!(decl.check_item(item), Ok(()), "{kind} {}", item.id);
            // Every key the plugin writes is one the resource declares.
            for key in item.fields.as_object().unwrap().keys() {
                assert!(decl.field(key).is_some(), "{kind} {}: {key}", item.id);
            }
            if kind == "repository" && item.fields.get("clone_url").is_some() {
                clone_urls += 1;
            }
        }
    }
    // A kept clone address is among the records, so its declaration is held against one.
    assert!(clone_urls > 0, "no repository record carries clone_url");
}

#[test]
fn a_repository_s_clone_address_carries_the_role_clone_url_and_nothing_else_does() {
    let m = Manifest::parse_strict(include_str!("../plugin.toml")).unwrap();
    assert_eq!(m.notes(), &[]);
    let f = m
        .resource("repository")
        .unwrap()
        .role_field(Role::CloneUrl)
        .unwrap();
    assert_eq!(
        (
            f.key.as_str(),
            f.label.as_str(),
            f.ty,
            f.sortable,
            f.filterable
        ),
        ("clone_url", "Clone address", FieldType::Text, false, false)
    );
    for other in ["branch", "issue", "pull_request"] {
        let decl = m.resource(other).unwrap();
        assert!(decl.role_field(Role::CloneUrl).is_none(), "{other}");
    }
}

#[test]
fn records_at_and_past_each_limit_are_kept_cut_to_fit() {
    for (kind, pulls) in [("issue", false), ("pull_request", true)] {
        let page = page_of(kind, edge_entries(pulls));
        let ids: Vec<_> = page.upserts.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "github.com/octo/alpha#50",
                "github.com/octo/alpha#51",
                "github.com/octo/alpha#52"
            ],
            "{kind}"
        );
        let mut keys = vec!["labels", "assignees"];
        if pulls {
            keys.push("reviewers");
        }
        for item in &page.upserts[..2] {
            for key in &keys {
                let tags = item.fields[key].as_array().unwrap();
                assert_eq!(tags.len(), 50, "{kind} {} {key}", item.id);
                assert!(
                    tags.iter()
                        .all(|t| t.as_str().unwrap().chars().count() == 128),
                    "{kind} {} {key}",
                    item.id
                );
            }
            assert_eq!(item.fields["status"], "open", "{kind}");
            assert_eq!(item.fields["created_at"], "2026-02-01T09:00:00+02:00");
        }
        // Values of the wrong kind are left out, not passed on.
        let wrong = page.upserts[2].fields.as_object().unwrap();
        let mut present: Vec<&str> = wrong.keys().map(String::as_str).collect();
        present.sort_unstable();
        let expected: &[&str] = if pulls {
            // A merged_at that is no time still says the change was merged,
            // and a list holding no login is an empty list.
            assert_eq!(wrong["status"], "merged");
            assert_eq!(wrong["reviewers"], json!([]));
            &["number", "reference", "repository", "reviewers", "status"]
        } else {
            &["number", "reference", "repository"]
        };
        assert_eq!(present, expected, "{kind}");
    }

    // A branch name past 1 KiB is skipped, not cut: its id would be another
    // branch's.
    let page = page_of("branch", edge_branches());
    let ids: Vec<_> = page.upserts.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            format!("github.com/octo/alpha@{}", "b".repeat(1024)).as_str(),
            "github.com/octo/alpha@wrong-kinds",
            "github.com/octo/alpha@no-commit"
        ]
    );
    let wrong = &page.upserts[1];
    assert!(wrong.fields.get("protected").is_none());
    assert!(wrong.fields.get("commit").is_none());
    assert!(wrong.version.is_none());

    let page = page_of("repository", edge_repository());
    let f = page.upserts[0].fields.as_object().unwrap();
    let mut present: Vec<&str> = f.keys().map(String::as_str).collect();
    present.sort_unstable();
    assert_eq!(present, ["description", "repository", "stars"]);
    assert_eq!(f["description"].as_str().unwrap().len(), 2048);
}

#[test]
fn the_sign_in_shows_gh_s_login_and_logout_and_checks_through_the_token() {
    let m = manifest();
    let s = m.sign_in().expect("GitHub declares [sign_in.command]");
    assert_eq!(
        (s.label.as_deref(), s.secrets.as_deref(), s.help.as_deref()),
        (None, None, None)
    );
    let c = s.command.as_ref().unwrap();
    assert_eq!(c.command, "gh");
    assert_eq!(c.sign_in, ["auth", "login"]);
    assert_eq!(
        c.sign_out.as_deref(),
        Some(&["auth".to_owned(), "logout".to_owned()][..])
    );
    assert_eq!(
        (c.check.as_deref(), c.signed_out_exit.as_slice()),
        (None, &[][..])
    );
    assert_eq!(s.secret_keys(m.secrets()), ["token"]);
}

/// GitHub's compare page, as the role declares it.
const COMPARE: &str = "https://github.com/{path}/compare/{base}...{head}?expand=1";

/// The role's `hosts` line in GitHub's manifest.
const ROLE_HOSTS: &str = "hosts = [\"github.com\"]";

#[test]
fn github_is_the_host_of_github_com_and_gives_git_its_token() {
    let m = Manifest::parse_strict(include_str!("../plugin.toml")).unwrap();
    assert_eq!(m.notes(), &[]);
    let role = m
        .provides()
        .host
        .as_ref()
        .expect("GitHub declares [provides.host]");
    assert_eq!(role.hosts, ["github.com"]);
    let git = role.git.as_ref().expect("the role gives git a secret");
    assert_eq!(
        (git.secret.as_str(), git.user.as_str()),
        ("token", "x-access-token")
    );
    assert_eq!(role.pull_request.as_deref(), Some("open_pull_request"));
    let compare = role
        .compare
        .as_deref()
        .expect("the role declares a compare page");
    assert_eq!(compare, COMPARE);
    // Filled with `origin`'s own spelling, as the daemon fills it.
    let filled = compare
        .replace("{path}", "Octo/Alpha")
        .replace("{base}", "main")
        .replace("{head}", "agent/mercury-1a2b3c4d");
    assert_eq!(
        filled,
        "https://github.com/Octo/Alpha/compare/main...agent/mercury-1a2b3c4d?expand=1"
    );
    // The plugin's own requests, and the token in them, still go to the API host alone.
    assert_eq!(m.hosts(), ["api.github.com"]);
    assert_eq!(m.secrets()[0].hosts, ["api.github.com"]);
}

#[test]
fn the_role_binds_open_pull_request_with_its_draft_and_its_closing_issue() {
    let m = Manifest::parse_strict(include_str!("../plugin.toml")).unwrap();
    let b = m.pull_request_binding().expect("the role binds an action");
    assert_eq!(
        (
            b.action.as_str(),
            b.resource.as_str(),
            b.draft,
            b.closes.as_deref()
        ),
        ("open_pull_request", "repository", true, Some("issue"))
    );
}

#[test]
fn the_role_takes_only_exact_host_names() {
    let source = include_str!("../plugin.toml");
    // The role's line is there once, so each replacement below changes it.
    assert_eq!(source.matches(ROLE_HOSTS).count(), 1);
    // Two exact names are taken: the refusals below are about the names.
    let two = source.replacen(
        ROLE_HOSTS,
        "hosts = [\"github.com\", \"gist.github.com\"]",
        1,
    );
    let parsed = Manifest::parse(&two);
    assert!(parsed.is_ok(), "{:?}", parsed.err());
    for host in [
        "*.github.com",
        ".github.com",
        "github.com.",
        "github.com:443",
        "GitHub.com",
        "github",
        "https://github.com",
    ] {
        let text = source.replacen(ROLE_HOSTS, &format!("hosts = [{host:?}]"), 1);
        assert_eq!(
            Manifest::parse(&text).err(),
            Some(ManifestError::HostBadHosts),
            "{host}"
        );
    }
}
