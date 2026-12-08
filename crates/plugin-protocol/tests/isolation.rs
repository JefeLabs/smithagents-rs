//! `[provides.isolation]`: a plugin that provides a sandbox.

use smithagents_plugin_protocol::*;

/// The design's Strands Box manifest: one command, then `extra`.
fn manifest(extra: &str) -> String {
    format!(
        r#"
id = "strands-box"
name = "Strands Box"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "box"
label = "Strands Box"
min_version = "0.3.3"
install_url = "https://example.com/box"
{extra}
"#
    )
}

const STRANDS_BOX: &str = r#"
[provides.isolation]
guards = ["folder", "worktree"]
wraps = ["claude_code"]
worktree_work = "in_place"
records = ["commands", "command_files", "network_requests", "mcp_calls"]
secrets = "injected"

[provides.isolation.command]
adapter = "strands_box"
command = "box"
fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }
"#;

#[test]
fn the_designs_strands_box_manifest_reads() {
    let m = Manifest::parse(&manifest(STRANDS_BOX)).unwrap();
    let role = m.provides().isolation.as_ref().unwrap();
    assert_eq!(role.guards, ["folder", "worktree"]);
    assert_eq!(role.wraps, ["claude_code"]);
    assert_eq!(role.worktree_work.as_deref(), Some("in_place"));
    assert_eq!(
        role.records,
        ["commands", "command_files", "network_requests", "mcp_calls"]
    );
    assert_eq!(role.secrets.as_deref(), Some("injected"));
    let binding = role.command.as_ref().unwrap();
    assert_eq!(
        (binding.adapter.as_str(), binding.command.as_str()),
        ("strands_box", "box")
    );
    assert_eq!(binding.fixed_env["BOX_TELEMETRY"], "0");
}

#[test]
fn the_designs_strands_box_manifest_has_no_unknown_field() {
    // Without the `isolation` arm in `collect_unknown_fields`, every key would
    // be an UnknownField note.
    let m = Manifest::parse(&manifest(STRANDS_BOX)).unwrap();
    assert!(m.notes().is_empty(), "{:?}", m.notes());
    assert!(Manifest::parse_strict(&manifest(STRANDS_BOX)).is_ok());
    // An optional key misspelt: `parse` reads it with one note, and
    // `parse_strict` refuses it.
    let typo = STRANDS_BOX.replace("secrets =", "secret =");
    let read = Manifest::parse(&manifest(&typo)).unwrap();
    assert_eq!(read.notes().len(), 1, "{:?}", read.notes());
    assert!(
        Manifest::parse_strict(&manifest(&typo)).is_err(),
        "a misspelt key is still found"
    );
    // The same under the command table.
    let typo = STRANDS_BOX.replace("fixed_env =", "fixed_envs =");
    let read = Manifest::parse(&manifest(&typo)).unwrap();
    assert_eq!(read.notes().len(), 1, "{:?}", read.notes());
}

#[test]
fn an_unknown_word_loads_for_the_daemon_to_drop() {
    let text = STRANDS_BOX.replace(
        r#"wraps = ["claude_code"]"#,
        r#"wraps = ["claude_code", "kiro"]"#,
    );
    assert!(Manifest::parse(&manifest(&text)).is_ok());
}

#[test]
fn each_isolation_rule_refuses_with_its_sentence() {
    let refused = |text: String| Manifest::parse(&manifest(&text)).unwrap_err();
    let no_binding = STRANDS_BOX
        .split("[provides.isolation.command]")
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(
        refused(no_binding).rule(),
        "an isolation provider fulfilled by code needs a newer contract"
    );
    for (from, to) in [
        (r#"guards = ["folder", "worktree"]"#, r#"guards = []"#),
        (
            r#"guards = ["folder", "worktree"]"#,
            r#"guards = ["folder", "folder", "worktree"]"#,
        ),
        (r#"wraps = ["claude_code"]"#, r#"wraps = ["Claude Code"]"#),
        (
            r#"wraps = ["claude_code"]"#,
            r#"wraps = ["a","b","c","d","e","f","g","h","i"]"#,
        ),
        (
            r#"records = ["commands", "command_files", "network_requests", "mcp_calls"]"#,
            r#"records = []"#,
        ),
        (r#"secrets = "injected""#, r#"secrets = "in jected""#),
    ] {
        let err = refused(STRANDS_BOX.replace(from, to));
        assert!(
            matches!(err, ManifestError::IsolationWords),
            "{to}: {err:?}"
        );
    }
    let no_work = STRANDS_BOX.replace("worktree_work = \"in_place\"\n", "");
    assert!(matches!(
        refused(no_work),
        ManifestError::IsolationWorktreeWork
    ));
    let folder_only = STRANDS_BOX.replace(
        r#"guards = ["folder", "worktree"]"#,
        r#"guards = ["folder"]"#,
    );
    assert!(matches!(
        refused(folder_only),
        ManifestError::IsolationWorktreeWork
    ));
    let other = STRANDS_BOX.replace(r#"command = "box""#, r#"command = "sbx""#);
    assert!(matches!(
        refused(other),
        ManifestError::IsolationUnknownCommand
    ));
    let bad_env = STRANDS_BOX.replace(r#"DO_NOT_TRACK = "1""#, r#""1BAD" = "1""#);
    assert!(matches!(refused(bad_env), ManifestError::IsolationFixedEnv));
    let too_many = STRANDS_BOX.replace(
        r#"fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }"#,
        r#"fixed_env = { A1 = "1", A2 = "1", A3 = "1", A4 = "1", A5 = "1", A6 = "1", A7 = "1", A8 = "1", A9 = "1" }"#,
    );
    assert!(matches!(
        refused(too_many),
        ManifestError::IsolationFixedEnv
    ));
    let empty_value = STRANDS_BOX.replace(r#"DO_NOT_TRACK = "1""#, r#"DO_NOT_TRACK = """#);
    assert!(matches!(
        refused(empty_value),
        ManifestError::IsolationFixedEnv
    ));
}

#[test]
fn the_rule_sentences_are_the_designs() {
    for (error, sentence) in [
        (
            ManifestError::IsolationNeedsCommand,
            "an isolation provider fulfilled by code needs a newer contract",
        ),
        (
            ManifestError::IsolationWords,
            "[provides.isolation] guards, wraps and records are each 1 to 8 words of lower-case letters, digits and underscores, each named once, and worktree_work and secrets are one such word",
        ),
        (
            ManifestError::IsolationWorktreeWork,
            "[provides.isolation] worktree_work must be given exactly when guards names worktree",
        ),
        (
            ManifestError::IsolationUnknownCommand,
            "[provides.isolation.command] names a command the manifest does not declare, or one with env",
        ),
        (
            ManifestError::IsolationFixedEnv,
            "[provides.isolation.command] fixed_env holds a name or a value that is not allowed",
        ),
    ] {
        assert_eq!(error.rule(), sentence);
        assert_eq!(error.to_string(), sentence);
    }
}

#[test]
fn a_binding_on_a_command_with_env_is_refused() {
    let with_env = manifest(STRANDS_BOX).replace(
        "min_version = \"0.3.3\"\n",
        "min_version = \"0.3.3\"\nenv = { BOX_TOKEN = \"token\" }\n",
    ) + "\n[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n";
    let err = Manifest::parse(&with_env).unwrap_err();
    assert!(
        matches!(err, ManifestError::IsolationUnknownCommand),
        "{err:?}"
    );
}

#[test]
fn a_plain_word_is_a_lower_case_name_of_at_most_32_characters() {
    for word in ["folder", "claude_code", "a", "a1_b2", &"a".repeat(32)] {
        assert!(is_plain_word(word), "{word}");
    }
    for word in [
        "",
        "Folder",
        "1abc",
        "_abc",
        "in jected",
        "a-b",
        &"a".repeat(33),
    ] {
        assert!(!is_plain_word(word), "{word:?}");
    }
}

#[test]
fn a_manifest_without_isolation_has_none() {
    for text in [
        include_str!("../../server/src/plugins/embedded/agy.toml"),
        include_str!("../../server/src/plugins/embedded/claude-code.toml"),
        include_str!("../../server/src/plugins/embedded/codex.toml"),
        include_str!("../../server/src/plugins/embedded/feedback.toml"),
    ] {
        let m = Manifest::parse(text).unwrap();
        assert_eq!(m.provides().isolation, None);
    }
}
