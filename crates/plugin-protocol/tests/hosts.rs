//! `[provides.host]`: a plugin that serves git hosts.

use smithagents_plugin_protocol::*;

/// A contract-2 plugin of the test's own: a repository resource, a ticket resource, the
/// action the role binds and a secret.
const BASE: &str = r#"
id = "git-host"
name = "Git Host"
version = "0.1.0"
contract = 2
host = "in-process"
hosts = ["api.git.example.com"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["api.git.example.com"]

[[resources]]
kind = "repos"
label = "Repositories"
interval_secs = 3600
shape = "repository"

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"
role = "repository"

[[resources]]
kind = "issues"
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
  { value = "closed", label = "Closed", tone = "neutral", category = "done" },
]

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"
role = "repository"

[[actions]]
id = "open"
label = "Open pull request"
effect = "remote"
applies_to = { resource = "repos", scope = "row" }
inputs = [
  { key = "head", label = "Branch", type = "text", required = true },
  { key = "base", label = "Into branch", type = "text", required = true },
  { key = "title", label = "Title", type = "text", required = true },
  { key = "body", label = "Description", type = "text", multiline = true },
  { key = "draft", label = "Draft", type = "bool" },
  { key = "closes", label = "Closes", type = "text", options_from = { resource = "issues" } },
]
"#;

const ROLE: &str = r#"
[provides.host]
hosts = ["git.example.com"]
git = { secret = "token", user = "x-access-token" }
pull_request = "open"
compare = "https://git.example.com/{path}/compare/{base}...{head}?expand=1"
"#;

fn parse(base: &str, role: &str) -> Result<Manifest, ManifestError> {
    Manifest::parse(&format!("{base}{role}"))
}

/// The refusal of `role` over `base`, which must be `want`, with its rule as its text.
#[track_caller]
fn refused_on(base: &str, role: &str, want: fn(&ManifestError) -> bool, rule: &str) {
    let e = match parse(base, role) {
        Ok(_) => panic!("{role} over {base} was taken"),
        Err(e) => e,
    };
    assert!(want(&e), "{e:?} for {role} over {base}");
    assert_eq!((e.rule(), e.to_string().as_str()), (rule, rule));
}

#[track_caller]
fn refused(role: &str, want: fn(&ManifestError) -> bool, rule: &str) {
    refused_on(BASE, role, want, rule);
}

const HOSTS_RULE: &str = "[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once";

#[test]
fn the_role_reads_with_every_key_and_no_note() {
    let m = parse(BASE, ROLE).unwrap();
    let role = m.provides().host.as_ref().unwrap();
    assert_eq!(role.hosts, ["git.example.com"]);
    let git = role.git.as_ref().unwrap();
    assert_eq!(
        (git.secret.as_str(), git.user.as_str()),
        ("token", "x-access-token")
    );
    assert_eq!(role.pull_request.as_deref(), Some("open"));
    assert_eq!(
        role.compare.as_deref(),
        Some("https://git.example.com/{path}/compare/{base}...{head}?expand=1")
    );
    assert!(m.notes().is_empty(), "{:?}", m.notes());
    assert!(Manifest::parse_strict(&format!("{BASE}{ROLE}")).is_ok());
}

#[test]
fn hosts_alone_is_a_role() {
    let m = parse(
        BASE,
        "[provides.host]\nhosts = [\"git.example.com\", \"git.example.org\"]\n",
    )
    .unwrap();
    let role = m.provides().host.as_ref().unwrap();
    assert_eq!(role.hosts, ["git.example.com", "git.example.org"]);
    assert_eq!(
        (
            role.git.is_none(),
            role.pull_request.is_none(),
            role.compare.is_none()
        ),
        (true, true, true)
    );
    assert_eq!(m.pull_request_binding(), None);
}

#[test]
fn a_manifest_without_the_role_reads_as_before() {
    let m = parse(BASE, "").unwrap();
    assert!(m.provides().host.is_none());
    assert!(m.notes().is_empty(), "{:?}", m.notes());
    assert_eq!(m.pull_request_binding(), None);
}

#[test]
fn the_bound_action_is_read_as_the_daemon_calls_it() {
    let b = parse(BASE, ROLE).unwrap().pull_request_binding().unwrap();
    assert_eq!(
        (
            b.action.as_str(),
            b.resource.as_str(),
            b.draft,
            b.closes.as_deref()
        ),
        ("open", "repos", true, Some("issues"))
    );
    let lean = BASE
        .replace(
            "  { key = \"draft\", label = \"Draft\", type = \"bool\" },\n",
            "",
        )
        .replace(
            "  { key = \"closes\", label = \"Closes\", type = \"text\", options_from = { resource = \"issues\" } },\n",
            "",
        );
    let b = parse(&lean, ROLE).unwrap().pull_request_binding().unwrap();
    assert_eq!((b.draft, b.closes), (false, None));
}

#[test]
fn a_misspelt_key_is_a_note_and_parse_strict_refuses_it() {
    for typo in [
        ROLE.replace("compare =", "compares ="),
        ROLE.replace(
            "user = \"x-access-token\" }",
            "user = \"x-access-token\", helper = \"store\" }",
        ),
    ] {
        let m = parse(BASE, &typo).unwrap();
        assert_eq!(m.notes().len(), 1, "{:?}", m.notes());
        assert!(
            Manifest::parse_strict(&format!("{BASE}{typo}")).is_err(),
            "{typo}"
        );
    }
}

#[test]
fn bad_hosts_are_refused() {
    let nine = (1..=9)
        .map(|n| format!("\"h{n}.example.com\""))
        .collect::<Vec<_>>()
        .join(", ");
    let long = format!("\"{}.example.com\"", "a".repeat(242)); // 254 characters
    for hosts in [
        "[]".to_owned(),
        "[\"Git.example.com\"]".into(),
        "[\"git.example.com:8443\"]".into(),
        "[\"localhost\"]".into(),
        "[\".git.example.com\"]".into(),
        "[\"git.example.com-\"]".into(),
        "[\"git_lab.example.com\"]".into(),
        "[\"git.example.com\", \"git.example.com\"]".into(),
        format!("[{nine}]"),
        format!("[{long}]"),
    ] {
        let role = ROLE.replace("hosts = [\"git.example.com\"]", &format!("hosts = {hosts}"));
        refused(
            &role,
            |e| matches!(e, ManifestError::HostBadHosts),
            HOSTS_RULE,
        );
    }
    refused(
        "[provides.host]\npull_request = \"open\"\n",
        |e| matches!(e, ManifestError::HostBadHosts),
        HOSTS_RULE,
    );
    let eight = (1..=8)
        .map(|n| format!("\"h{n}.example.com\""))
        .collect::<Vec<_>>()
        .join(", ");
    let longest = format!("\"{}.example.com\"", "a".repeat(241)); // 253 characters
    for hosts in [format!("[{eight}]"), format!("[{longest}]")] {
        assert!(
            parse(BASE, &format!("[provides.host]\nhosts = {hosts}\n")).is_ok(),
            "{hosts}"
        );
    }
}

#[test]
fn git_names_a_declared_secret_and_a_plain_user() {
    refused(
        &ROLE.replace("secret = \"token\"", "secret = \"password\""),
        |e| matches!(e, ManifestError::HostUnknownSecret),
        "[provides.host] git names a secret the plugin does not declare",
    );
    let user_rule = "[provides.host] git user must be 1 to 128 characters with no control, hidden or white-space character and no colon";
    for user in [
        "\"\"".to_owned(),
        "\"x access\"".into(),
        "\"x:y\"".into(),
        "\"x\\u0007y\"".into(),
        "\"x\\u200by\"".into(), // a zero-width space
        "\"x\\u00a0y\"".into(), // a no-break space
        format!("\"{}\"", "u".repeat(129)),
    ] {
        let role = ROLE.replace("user = \"x-access-token\"", &format!("user = {user}"));
        refused(
            &role,
            |e| matches!(e, ManifestError::HostBadGitUser),
            user_rule,
        );
    }
    refused(
        &ROLE.replace(", user = \"x-access-token\"", ""),
        |e| matches!(e, ManifestError::HostBadGitUser),
        user_rule,
    );
    let role = ROLE.replace(
        "user = \"x-access-token\"",
        &format!("user = \"{}\"", "u".repeat(128)),
    );
    assert!(parse(BASE, &role).is_ok());
}

#[test]
fn pull_request_names_a_declared_action() {
    refused(
        &ROLE.replace("pull_request = \"open\"", "pull_request = \"close\""),
        |e| matches!(e, ManifestError::HostUnknownAction),
        "[provides.host] pull_request names an action the plugin does not declare",
    );
}

const ACTION_RULE: &str = "[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input";

/// `BASE` changed in the ways that leave the bound action without the shape a pull request needs.
fn bad_actions() -> Vec<String> {
    let head = "  { key = \"head\", label = \"Branch\", type = \"text\", required = true },\n";
    let body =
        "  { key = \"body\", label = \"Description\", type = \"text\", multiline = true },\n";
    let draft = "  { key = \"draft\", label = \"Draft\", type = \"bool\" },\n";
    let closes = "options_from = { resource = \"issues\" }";
    let reviewer =
        "  { key = \"reviewer\", label = \"Reviewer\", type = \"text\", required = true },\n";
    vec![
        BASE.replace("scope = \"row\"", "scope = \"selection\""),
        BASE.replace(
            "resource = \"repos\", scope",
            "resource = [\"repos\", \"issues\"], scope",
        ),
        BASE.replace(
            "resource = \"repos\", scope",
            "resource = \"issues\", scope",
        ),
        BASE.replace(head, ""),
        BASE.replace(head, &head.replace(", required = true", "")),
        BASE.replace(
            "key = \"title\", label = \"Title\", type = \"text\"",
            "key = \"title\", label = \"Title\", type = \"number\"",
        ),
        BASE.replace(body, ""),
        BASE.replace(body, &body.replace(" }", ", required = true }")),
        BASE.replace(body, &body.replace(", multiline = true", "")),
        BASE.replace(draft, &draft.replace("type = \"bool\"", "type = \"text\"")),
        BASE.replace(closes, "multiline = false"),
        BASE.replace(closes, "options_from = { resource = \"repos\" }"),
        BASE.replace(head, &format!("{head}{reviewer}")),
    ]
}

#[test]
fn the_bound_action_has_the_shape_a_pull_request_needs() {
    for base in bad_actions() {
        assert!(
            parse(&base, "").is_ok(),
            "the fixture reads without the role: {base}"
        );
        refused_on(
            &base,
            ROLE,
            |e| matches!(e, ManifestError::HostBadPullRequestAction),
            ACTION_RULE,
        );
    }
    // Another input that is not required is allowed.
    let head = "  { key = \"head\", label = \"Branch\", type = \"text\", required = true },\n";
    let extra = BASE.replace(
        head,
        &format!("{head}  {{ key = \"reviewer\", label = \"Reviewer\", type = \"text\" }},\n"),
    );
    assert!(parse(&extra, ROLE).is_ok());
}

/// BASE's action made local, bound to a command the manifest declares (`check_actions` asks a
/// local action for one before the role is read).
fn local_base() -> String {
    format!(
        "{}\n[actions.command]\nname = \"git-host\"\nargs = [\"open\"]\n\n[[commands]]\nname = \"git-host\"\nlabel = \"Git host\"\n",
        BASE.replace("effect = \"remote\"", "effect = \"local\"")
    )
}

#[test]
fn a_local_action_opens_no_pull_request() {
    let base = local_base();
    assert!(
        parse(&base, "").is_ok(),
        "the fixture reads without the role"
    );
    refused_on(
        &base,
        ROLE,
        |e| matches!(e, ManifestError::HostBadPullRequestAction),
        ACTION_RULE,
    );
}

#[test]
fn compare_is_an_https_address_on_a_host_of_the_role() {
    let rule = "[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with no control, hidden or white-space character, with {path}, {base} and {head} each at most once and no other braces";
    let at = "compare = \"https://git.example.com/{path}/compare/{base}...{head}?expand=1\"";
    let padded = |n: usize| {
        format!(
            "compare = \"https://git.example.com/{}\"",
            "p".repeat(n - "https://git.example.com/".len())
        )
    };
    for compare in [
        "compare = \"http://git.example.com/{path}\"".to_owned(),
        "compare = \"https://git.example.org/{path}\"".into(),
        "compare = \"https://git.example.com.other.example/{path}\"".into(),
        "compare = \"https://git.example.com\"".into(),
        "compare = \"https://git.example.com/{path}/{path}\"".into(),
        "compare = \"https://git.example.com/{owner}\"".into(),
        "compare = \"https://git.example.com/{path}}\"".into(),
        "compare = \"https://git.example.com/{path} x\"".into(),
        "compare = \"https://git.example.com/{path}\\u200d\"".into(),
        "compare = \"https://git.example.com/{path}/{base}/{base}\"".into(),
        "compare = \"https://git.example.com/{path}/{head}/{head}\"".into(),
        "compare = \"https://git.example.com/{path}\\u0007\"".into(),
        "compare = \"https://git.example.com/{ba{path}se}\"".into(),
        "compare = \"https://git.example.com/{he{path}ad}\"".into(),
        "compare = \"https://git.example.com/{he{base}ad}\"".into(),
        padded(513),
    ] {
        refused(
            &ROLE.replace(at, &compare),
            |e| matches!(e, ManifestError::HostBadCompare),
            rule,
        );
    }
    for compare in [
        "compare = \"https://git.example.com/{path}\"".to_owned(),
        "compare = \"https://git.example.com/compare\"".into(),
        "compare = \"https://git.example.com/{head}/{base}/{path}\"".into(),
        padded(512),
    ] {
        assert!(
            parse(BASE, &ROLE.replace(at, &compare)).is_ok(),
            "{compare}"
        );
    }
}
