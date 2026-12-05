//! `host = "command"` and a resource's `[resources.command]`: the
//! declaration, the rules that refuse a wrong one, and how the binding's
//! arguments are made from a cursor and the settings.

use smithagents_plugin_protocol::*;

const BASE: &str = r#"
id = "efforts"
name = "Efforts"
version = "0.1.0"
contract = 1
host = "command"

[[commands]]
name = "work"
label = "Work"

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60

[resources.command]
name = "work"
args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"], ["--settings", "{settings}"]]
"#;

fn binding() -> ResourceCommand {
    Manifest::parse(BASE).unwrap().resources()[0]
        .command
        .clone()
        .unwrap()
}

/// A line added after `host = "command"`, where top-level keys belong.
fn add_top(line: &str) -> String {
    BASE.replacen(
        "host = \"command\"\n",
        &format!("host = \"command\"\n{line}\n"),
        1,
    )
}

fn drop_binding() -> String {
    BASE.split("\n[resources.command]")
        .next()
        .unwrap()
        .to_string()
}

fn binding_in_a_wasm_plugin() -> String {
    BASE.replacen(
        "host = \"command\"\n",
        "host = \"wasm\"\nentry = \"x.wasm\"\n",
        1,
    )
}

fn rename_binding_command(name: &str) -> String {
    BASE.replacen(
        "[resources.command]\nname = \"work\"",
        &format!("[resources.command]\nname = \"{name}\""),
        1,
    )
}

fn with_args(args: &str) -> String {
    format!("{}args = {args}\n", BASE.split("args = ").next().unwrap())
}

fn with_timeout(secs: u32) -> String {
    format!("{BASE}timeout_secs = {secs}\n")
}

fn an_action_with_no_command() -> String {
    format!("{BASE}\n[[actions]]\nid = \"finish\"\nlabel = \"Finish\"\neffect = \"remote\"\n")
}

#[test]
fn a_command_plugin_parses_with_its_binding() {
    let m = Manifest::parse(BASE).unwrap();
    assert_eq!(m.host(), HostMode::Command);
    assert_eq!(m.host().to_string(), "command");
    assert_eq!(m.entry(), None);
    let c = m.resources()[0].command.as_ref().unwrap();
    assert_eq!((c.name.as_str(), c.timeout_secs), ("work", 60));
}

#[test]
fn the_arguments_are_made_from_the_cursor_and_the_settings_as_whole_arguments() {
    let c = binding();
    assert_eq!(
        c.args_for(None, "{}").unwrap(),
        ["plugin", "sync", "effort", "--settings", "{}"]
    );
    assert_eq!(
        c.args_for(Some(""), "{}").unwrap(),
        c.args_for(None, "{}").unwrap()
    );
    assert_eq!(
        c.args_for(Some("p 2 $HOME"), r#"{"a":"b c"}"#).unwrap(),
        [
            "plugin",
            "sync",
            "effort",
            "--cursor",
            "p 2 $HOME",
            "--settings",
            r#"{"a":"b c"}"#
        ]
    );
}

#[test]
fn a_cursor_or_settings_text_that_could_not_be_given_names_the_placeholder_not_the_value() {
    let c = binding();
    assert_eq!(
        c.args_for(Some("-x"), "{}"),
        Err(ArgError::LeadingDash("{cursor}".into()))
    );
    for bad in [
        "a\nb",
        "a\rb",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{2029}b",
        "a\0b",
    ] {
        assert_eq!(
            c.args_for(Some(bad), "{}"),
            Err(ArgError::Unsafe("{cursor}".into())),
            "{bad:?}"
        );
    }
    assert_eq!(
        c.args_for(None, "{\"a\":\"x\u{2028}y\"}"),
        Err(ArgError::Unsafe("{settings}".into()))
    );
    assert!(!c
        .args_for(Some("-x"), "{}")
        .unwrap_err()
        .to_string()
        .contains("-x"));
}

#[test]
fn a_placeholder_with_no_value_is_refused_never_dropped_with_its_group() {
    let c = binding();
    // Only a `{cursor}` with no value drops its group.
    assert_eq!(
        c.args_for(None, "{}").unwrap(),
        ["plugin", "sync", "effort", "--settings", "{}"]
    );
    // An empty settings text is `NoValue` as a member of a group...
    assert_eq!(
        c.args_for(Some("p2"), ""),
        Err(ArgError::NoValue("{settings}".into()))
    );
    // ...and as a bare word.
    let bare = Manifest::parse(&with_args(r#"["x", "{settings}"]"#))
        .unwrap()
        .resources()[0]
        .command
        .clone()
        .unwrap();
    assert_eq!(
        bare.args_for(None, ""),
        Err(ArgError::NoValue("{settings}".into()))
    );
    assert_eq!(bare.args_for(None, "{}").unwrap(), ["x", "{}"]);
}

#[test]
fn a_wrong_declaration_is_refused_with_its_rule() {
    // (what to change in BASE, the Display text's words, the rule() sentence)
    const ARGS: &str = "a resource's command arguments are not valid";
    const TIMEOUT: &str = "a resource's command timeout is outside 1 to 300 seconds";
    for (edit, shown, rule) in [
        (
            add_top("entry = \"x\""),
            "has no entry file",
            "a plugin whose host is command has no entry file",
        ),
        (
            add_top("hosts = [\"api.example.com\"]"),
            "makes no HTTP requests",
            "a plugin whose host is command makes no HTTP requests, so it declares no hosts",
        ),
        (
            drop_binding(),
            "has no [resources.command]",
            "a plugin whose host is command lists every resource through a command: a resource has no [resources.command]",
        ),
        (
            binding_in_a_wasm_plugin(),
            "belongs to a plugin whose host is command",
            "a [resources.command] belongs to a plugin whose host is command",
        ),
        (
            rename_binding_command("nope"),
            "names a command the plugin does not declare",
            "a resource's [resources.command] names a command the plugin does not declare",
        ),
        (
            with_args(r#"["a","{cursor}"]"#),
            "must be a member of a group",
            ARGS,
        ),
        (
            with_args(r#"["a{settings}"]"#),
            "not exactly {cursor} or {settings}",
            ARGS,
        ),
        (
            with_args(r#"["{row.id}"]"#),
            "not exactly {cursor} or {settings}",
            ARGS,
        ),
        (with_args(r#"["a", []]"#), "a group is empty", ARGS),
        (
            with_args(&format!("[{}]", vec!["\"a\""; 65].join(","))),
            "more than 64 arguments",
            ARGS,
        ),
        (
            with_args(&format!("[\"{}\"]", "a".repeat(513))),
            "longer than 512 characters",
            ARGS,
        ),
        (with_args("[\"a\\u202eb\"]"), "hidden character", ARGS),
        (with_timeout(0), "outside 1 to 300", TIMEOUT),
        (with_timeout(301), "outside 1 to 300", TIMEOUT),
        (
            an_action_with_no_command(),
            "must be fulfilled by a command",
            "an action of a plugin whose host is command must be fulfilled by a command",
        ),
    ] {
        let err = Manifest::parse(&edit).unwrap_err();
        assert!(err.to_string().contains(shown), "{shown}: {err}");
        assert_eq!(err.rule(), rule, "{shown}");
    }
    for secs in [1, 60, 300] {
        assert!(Manifest::parse(&with_timeout(secs)).is_ok());
    }
    // An unknown key of the table is tolerated by forward-compat parse (with note) and refused by parse_strict.
    let extra = format!("{BASE}\nretries = 3\n");
    let m = Manifest::parse(&extra).unwrap();
    assert!(m
        .notes()
        .iter()
        .any(|n| matches!(n, ManifestNote::UnknownField { .. })));
    assert!(matches!(
        Manifest::parse_strict(&extra),
        Err(ManifestError::UnknownField { .. })
    ));
}
