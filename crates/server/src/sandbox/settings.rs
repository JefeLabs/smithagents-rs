//! The rules a sandbox's settings in the agent defaults keep, each with its
//! sentence. A sentence names a rule, never what was typed.

use smithagents_core::sandbox::{
    RouteHeader, RouteKind, SandboxSettings, SecretRoute, MAX_BOX_TOOLS, MAX_ROUTE_HOSTS,
};
use smithagents_plugin_protocol::CommandDecl;

/// Strands Box's tools: 1 to [`MAX_BOX_TOOLS`] names that look like this.
pub const TOOLS_RULE: &str = "Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens";
/// A route's variable.
pub const VARIABLE_RULE: &str = "a route's variable is a name of at most 128 letters, digits and underscores that does not begin with a digit";
/// A variable with two routes.
pub const TWICE_RULE: &str = "each variable has at most one route";
/// A route on a program's sign-in or folder variable.
pub const SIGN_IN_RULE: &str =
    "a program's sign-in variable reaches a sandbox its own way, never by a route";
/// An inject route's hosts and header.
pub const INJECT_RULE: &str = "an inject route names 1 to 8 hosts, each a plain host name such as api.example.com, and a header";
/// A header's own name.
pub const HEADER_RULE: &str = "a header's name is 1 to 64 letters, digits and hyphens";
/// A plain route's hosts and header.
pub const PLAIN_RULE: &str = "a plain route names no host and no header";

/// The first rule `settings` breaks, as its sentence; `is_sign_in` says
/// whether a name is a program's sign-in or folder variable. The default
/// sandbox is accepted whatever the tool's state.
pub fn refusal(
    settings: &SandboxSettings,
    is_sign_in: impl Fn(&str) -> bool,
) -> Option<&'static str> {
    let tools = &settings.strands_box.tools;
    if tools.is_empty() || tools.len() > MAX_BOX_TOOLS || !tools.iter().all(|t| is_tool_name(t)) {
        return Some(TOOLS_RULE);
    }
    for (at, route) in settings.routes.iter().enumerate() {
        let twice = settings.routes[..at]
            .iter()
            .any(|earlier| earlier.variable == route.variable);
        if let Some(rule) = route_refusal(route, twice, &is_sign_in) {
            return Some(rule);
        }
    }
    None
}

/// The first rule one route breaks; `twice`: an earlier route has its variable.
fn route_refusal(
    route: &SecretRoute,
    twice: bool,
    is_sign_in: &impl Fn(&str) -> bool,
) -> Option<&'static str> {
    if !CommandDecl::is_valid_env_name(&route.variable) {
        return Some(VARIABLE_RULE);
    }
    if twice {
        return Some(TWICE_RULE);
    }
    if is_sign_in(&route.variable) {
        return Some(SIGN_IN_RULE);
    }
    match route.kind {
        RouteKind::Inject => {
            let hosts_fit = (1..=MAX_ROUTE_HOSTS).contains(&route.hosts.len())
                && route.hosts.iter().all(|h| is_plain_host(h));
            match &route.header {
                Some(RouteHeader::Name(name)) if hosts_fit && !is_header_name(name) => {
                    Some(HEADER_RULE)
                }
                Some(_) if hosts_fit => None,
                _ => Some(INJECT_RULE),
            }
        }
        RouteKind::Plain => {
            (!route.hosts.is_empty() || route.header.is_some()).then_some(PLAIN_RULE)
        }
    }
}

/// `^[a-z][a-z0-9-]{0,31}$`.
fn is_tool_name(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() <= 32
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// 1 to 253 bytes of dot-separated labels, each 1 to 63 ASCII letters,
/// digits and hyphens, not beginning or ending with a hyphen: no scheme,
/// port, path, `*` or space.
pub fn is_plain_host(text: &str) -> bool {
    (1..=253).contains(&text.len())
        && text.split('.').all(|label| {
            let bytes = label.as_bytes();
            (1..=63).contains(&bytes.len())
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
                && bytes.first() != Some(&b'-')
                && bytes.last() != Some(&b'-')
        })
}

/// 1 to 64 ASCII letters, digits and hyphens.
pub fn is_header_name(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithagents_core::sandbox::{
        BoxSettings, RouteHeader, RouteKind, SandboxKind, SandboxSettings, SecretRoute,
    };

    fn route(
        variable: &str,
        kind: RouteKind,
        hosts: &[&str],
        header: Option<RouteHeader>,
    ) -> SecretRoute {
        SecretRoute {
            variable: variable.to_owned(),
            kind,
            hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
            header,
        }
    }

    fn with_routes(routes: Vec<SecretRoute>) -> SandboxSettings {
        SandboxSettings {
            routes,
            ..SandboxSettings::default()
        }
    }

    fn with_tools(tools: &[&str]) -> SandboxSettings {
        SandboxSettings {
            strands_box: BoxSettings {
                tools: tools.iter().map(|t| (*t).to_owned()).collect(),
                ..BoxSettings::default()
            },
            ..SandboxSettings::default()
        }
    }

    fn sign_in(name: &str) -> bool {
        name == "ANTHROPIC_API_KEY" || name == "CLAUDE_CONFIG_DIR"
    }

    fn refused_by(routes: Vec<SecretRoute>) -> Option<&'static str> {
        refusal(&with_routes(routes), sign_in)
    }

    #[test]
    fn each_sandbox_rule_and_its_sentence() {
        assert_eq!(refusal(&SandboxSettings::default(), sign_in), None);
        assert_eq!(
            refusal(&with_tools(&["git", "cargo", "a-b-1"]), sign_in),
            None
        );
        let long = "a".repeat(33);
        for bad in [
            vec![],
            vec!["Git"],
            vec!["1git"],
            vec!["git_x"],
            vec![long.as_str()],
        ] {
            assert_eq!(
                refusal(&with_tools(&bad), sign_in),
                Some(TOOLS_RULE),
                "{bad:?}"
            );
        }
        assert_eq!(
            refusal(&with_tools(&["git"; 17]), sign_in),
            Some(TOOLS_RULE)
        );
        assert_eq!(
            refused_by(vec![route("1X", RouteKind::Plain, &[], None)]),
            Some(VARIABLE_RULE)
        );
        // The sentence says the limit `is_valid_env_name` enforces: 128 bytes
        // pass, 129 are refused with it.
        let name = |n: usize| "V".repeat(n);
        assert_eq!(
            refused_by(vec![route(&name(128), RouteKind::Plain, &[], None)]),
            None
        );
        assert_eq!(
            refused_by(vec![route(&name(129), RouteKind::Plain, &[], None)]),
            Some(VARIABLE_RULE)
        );
        assert_eq!(
            refused_by(vec![
                route("A", RouteKind::Plain, &[], None),
                route("A", RouteKind::Plain, &[], None)
            ]),
            Some(TWICE_RULE)
        );
        for name in ["ANTHROPIC_API_KEY", "CLAUDE_CONFIG_DIR"] {
            assert_eq!(
                refused_by(vec![route(name, RouteKind::Plain, &[], None)]),
                Some(SIGN_IN_RULE)
            );
        }
        // The default is accepted whatever the tool's state.
        let set = SandboxSettings {
            default: Some(SandboxKind::DockerSandboxes),
            ..SandboxSettings::default()
        };
        assert_eq!(refusal(&set, sign_in), None);
    }

    #[test]
    fn the_inject_and_plain_route_rules_and_their_sentences() {
        let token = Some(RouteHeader::Token);
        for (hosts, header) in [
            (vec![], token.clone()),
            (vec!["api.github.com"], None),
            (vec!["https://api.github.com"], token.clone()),
            (vec!["api.github.com:443"], token.clone()),
            (vec!["*.github.com"], token.clone()),
            (vec!["h"; 9], token.clone()),
        ] {
            assert_eq!(
                refused_by(vec![route("GH", RouteKind::Inject, &hosts, header)]),
                Some(INJECT_RULE)
            );
        }
        assert_eq!(
            refused_by(vec![route(
                "GH",
                RouteKind::Inject,
                &["api.github.com"],
                Some(RouteHeader::Name("X Key".into()))
            )]),
            Some(HEADER_RULE)
        );
        assert_eq!(
            refused_by(vec![route(
                "L",
                RouteKind::Plain,
                &["api.github.com"],
                None
            )]),
            Some(PLAIN_RULE)
        );
        assert_eq!(
            refused_by(vec![route("L", RouteKind::Plain, &[], token)]),
            Some(PLAIN_RULE)
        );
        // A good route of each kind is accepted.
        assert_eq!(
            refused_by(vec![
                route(
                    "GH",
                    RouteKind::Inject,
                    &["api.github.com"],
                    Some(RouteHeader::Name("X-Api-Key".into()))
                ),
                route("L", RouteKind::Plain, &[], None)
            ]),
            None
        );
    }

    #[test]
    fn hosts_and_header_names_are_plain() {
        for good in ["api.example.com", "localhost", "a-b.c1.io", &"a".repeat(63)] {
            assert!(is_plain_host(good), "{good}");
        }
        let long_label = format!("{}.com", "a".repeat(64));
        let long_host = vec!["abcdefghi"; 30].join(".");
        for bad in [
            "",
            "-a.com",
            "a-.com",
            "a..com",
            ".a.com",
            "a.com.",
            "a b.com",
            "a_b.com",
            "*.a.com",
            "a.com:80",
            "a.com/x",
            "https://a.com",
            "é.com",
            long_label.as_str(),
            long_host.as_str(),
        ] {
            assert!(!is_plain_host(bad), "{bad}");
        }
        for good in ["Authorization", "X-Api-Key", "a", &"h".repeat(64)] {
            assert!(is_header_name(good), "{good}");
        }
        for bad in ["", "X Key", "X_Key", "X:Key", &"h".repeat(65), "é"] {
            assert!(!is_header_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_rule_sentences_are_the_plan_s() {
        // Each of the seven constants equals, exactly, its text in the plan;
        // none holds a `.` at its end (the 400's own sentence adds it) and
        // none names a value.
        let texts = [
            (
                TOOLS_RULE,
                "Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens",
            ),
            (
                VARIABLE_RULE,
                "a route's variable is a name of at most 128 letters, digits and underscores that does not begin with a digit",
            ),
            (TWICE_RULE, "each variable has at most one route"),
            (
                SIGN_IN_RULE,
                "a program's sign-in variable reaches a sandbox its own way, never by a route",
            ),
            (
                INJECT_RULE,
                "an inject route names 1 to 8 hosts, each a plain host name such as api.example.com, and a header",
            ),
            (
                HEADER_RULE,
                "a header's name is 1 to 64 letters, digits and hyphens",
            ),
            (PLAIN_RULE, "a plain route names no host and no header"),
        ];
        for (constant, text) in texts {
            assert_eq!(constant, text);
            assert!(!constant.ends_with('.'));
        }
    }
}
