//! How each variable of an agent's environment reaches a sandboxed agent:
//! as its sign-in, through an inject route, as it is, or not at all. Names
//! only: a value never passes through here.

use smithagents_core::agent::AgentProgram;
use smithagents_core::sandbox::{RouteHeader, RouteKind, SandboxKind, SecretRoute};
use smithagents_core::secrets::SignInRules;

/// Each variable of an agent's environment and the way it reaches the sandbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteTable {
    /// The program's own sign-in variables the environment holds: the tool's model route.
    pub sign_in: Vec<String>,
    /// Variables a proxy adds to requests to named hosts.
    pub inject: Vec<InjectRoute>,
    /// Variables that reach the sandbox as they are.
    pub plain: Vec<String>,
    /// Not given; always shown. Sorted by name.
    pub held_back: Vec<String>,
}

/// One inject route of an agent's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectRoute {
    pub variable: String,
    pub hosts: Vec<String>,
    pub header: RouteHeader,
}

/// How each of `names` (an agent's resolved environment, `AgentEnv::names`) reaches an agent of
/// `program` sandboxed by `kind`.
///
/// For each name: one of `program`'s sign-in variables is `sign_in`; a sign-in
/// variable or folder of another program, and `program`'s own folder, are left
/// out (they never reach this program, and no route could pass them); a name
/// with an inject route is `inject` for Strands Box and `held_back` for Docker
/// Sandboxes until its headers are known; a name with a plain route is
/// `plain`; any other is `held_back`. A route whose variable is not in
/// `names` is passed over.
pub fn route_table<'a>(
    kind: SandboxKind,
    program: AgentProgram,
    names: impl IntoIterator<Item = &'a str>,
    rules: &SignInRules,
    routes: &[SecretRoute],
) -> RouteTable {
    let own_variables = rules.rule(program).map(|rule| rule.variables.as_slice());
    let mut table = RouteTable::default();
    for name in names {
        match rules.program_of(name) {
            Some(owner) if owner == program => {
                if own_variables.is_some_and(|own| own.iter().any(|variable| variable == name)) {
                    table.sign_in.push(name.to_owned());
                }
            }
            Some(_) => {}
            None => place(kind, name, routes, &mut table),
        }
    }
    table.held_back.sort();
    table.held_back.dedup();
    table
}

/// Puts `name`, which no program's sign-in owns, where its route says.
fn place(kind: SandboxKind, name: &str, routes: &[SecretRoute], table: &mut RouteTable) {
    let route = routes.iter().find(|route| route.variable == name);
    match (route, kind) {
        (
            Some(SecretRoute {
                kind: RouteKind::Inject,
                hosts,
                header: Some(header),
                ..
            }),
            SandboxKind::StrandsBox,
        ) => table.inject.push(InjectRoute {
            variable: name.to_owned(),
            hosts: hosts.clone(),
            header: header.clone(),
        }),
        (
            Some(SecretRoute {
                kind: RouteKind::Plain,
                ..
            }),
            _,
        ) => table.plain.push(name.to_owned()),
        _ => table.held_back.push(name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithagents_core::secrets::{ProgramSignIn, CLAUDE_CODE_SIGN_IN};

    fn rules() -> SignInRules {
        SignInRules::new(vec![
            ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN),
            ProgramSignIn {
                program: AgentProgram::Codex,
                variables: vec!["OPENAI_API_KEY".into()],
                folder: None,
            },
        ])
        .unwrap_or_else(|name| panic!("two rules share {name}"))
    }

    fn routes() -> Vec<SecretRoute> {
        vec![
            SecretRoute {
                variable: "GH_TOKEN".into(),
                kind: RouteKind::Inject,
                hosts: vec!["api.github.com".into()],
                header: Some(RouteHeader::Token),
            },
            SecretRoute {
                variable: "LOG_LEVEL".into(),
                kind: RouteKind::Plain,
                hosts: vec![],
                header: None,
            },
            SecretRoute {
                variable: "ABSENT".into(),
                kind: RouteKind::Plain,
                hosts: vec![],
                header: None,
            },
        ]
    }

    const NAMES: [&str; 6] = [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "GH_TOKEN",
        "LOG_LEVEL",
        "NPM_TOKEN",
        "OPENAI_API_KEY",
    ];

    #[test]
    fn the_four_outcomes_for_strands_box() {
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            NAMES,
            &rules(),
            &routes(),
        );
        assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
        assert_eq!(
            t.inject,
            [InjectRoute {
                variable: "GH_TOKEN".into(),
                hosts: vec!["api.github.com".into()],
                header: RouteHeader::Token
            }]
        );
        assert_eq!(t.plain, ["LOG_LEVEL"]);
        assert_eq!(t.held_back, ["NPM_TOKEN"]); // OPENAI_API_KEY is Codex's, CLAUDE_CONFIG_DIR the folder: not listed
    }

    #[test]
    fn docker_sandboxes_holds_inject_routes_back_until_r_s10() {
        let t = route_table(
            SandboxKind::DockerSandboxes,
            AgentProgram::ClaudeCode,
            NAMES,
            &rules(),
            &routes(),
        );
        assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
        assert!(t.inject.is_empty());
        assert_eq!(t.plain, ["LOG_LEVEL"]);
        assert_eq!(t.held_back, ["GH_TOKEN", "NPM_TOKEN"]);
    }

    #[test]
    fn no_sign_in_variable_leaves_sign_in_empty() {
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["CLAUDE_CONFIG_DIR"],
            &rules(),
            &[],
        );
        assert!(t.sign_in.is_empty());
        assert!(
            t.held_back.is_empty(),
            "the folder is never listed: no route could pass it"
        );
    }

    #[test]
    fn the_held_back_names_are_sorted_and_a_route_is_not_a_sign_in() {
        // A route on a sign-in variable never passes it: the sign-in wins.
        let on_sign_in = vec![SecretRoute {
            variable: "ANTHROPIC_API_KEY".into(),
            kind: RouteKind::Plain,
            hosts: vec![],
            header: None,
        }];
        let t = route_table(
            SandboxKind::StrandsBox,
            AgentProgram::ClaudeCode,
            ["ZED", "ANTHROPIC_API_KEY", "ALPHA"],
            &rules(),
            &on_sign_in,
        );
        assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
        assert!(t.plain.is_empty());
        assert_eq!(t.held_back, ["ALPHA", "ZED"]);
    }
}
