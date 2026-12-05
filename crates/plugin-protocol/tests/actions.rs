//! A plugin's actions: their declaration in `plugin.toml`, the rules that
//! refuse one, the checks of what a run is given, and how a command
//! binding's arguments and directory are made from a record and inputs.

use serde_json::{json, Value};
use smithagents_plugin_protocol::*;

/// A built-in-looking plugin with one command and one resource.
const WORK: &str = r#"
id = "work"
name = "Work"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "work"
label = "Work"

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 300

[[resources.fields]]
key = "area"
label = "Area"
type = "text"

[[resources.fields]]
key = "task"
label = "Task"
type = "text"

[[resources.fields]]
key = "project_root"
label = "Project root"
type = "text"

[[resources.fields]]
key = "labels"
label = "Labels"
type = "tags"
"#;

/// The design's example of a command binding, as a local action on
/// `effort`.
const FINISH: &str = r#"
[[actions]]
id = "finish"
label = "Finish"
effect = "local"
applies_to = { resource = "effort", scope = "row" }

[actions.command]
name = "work"
args = ["finish", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]
cwd = "{row.project_root}"
timeout_secs = 600
refused_exit = [2]
output = "json"
"#;

/// FINISH's `applies_to`, after which its inputs are written.
const APPLIES: &str = "applies_to = { resource = \"effort\", scope = \"row\" }\n";
/// FINISH's arguments.
const ARGS: &str =
    r#"args = ["finish", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]"#;

fn parse(text: &str) -> Result<Manifest, ManifestError> {
    Manifest::parse(text)
}

/// WORK with FINISH.
fn work_finish() -> String {
    format!("{WORK}{FINISH}")
}

/// `text` with its first `from` replaced by `to`; `from` must be there, so
/// that a case never tests the text unchanged.
fn change(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from:?} is not in the text");
    text.replacen(from, to, 1)
}

/// `text`'s FINISH taking `inputs`, the items of a TOML array.
fn with_inputs(text: &str, inputs: &str) -> String {
    change(
        text,
        APPLIES,
        &format!("{APPLIES}inputs = [\n{inputs}\n]\n"),
    )
}

/// WORK with FINISH, its arguments replaced by `args`, the items of a TOML
/// array.
fn finish_args(args: &str) -> String {
    change(&work_finish(), ARGS, &format!("args = [{args}]"))
}

fn finish() -> ActionCommand {
    let m = parse(&work_finish()).unwrap();
    m.action("finish").unwrap().command.clone().unwrap()
}

/// The command of `text`'s action `finish`.
fn command_of(text: &str) -> ActionCommand {
    let m = parse(text).unwrap();
    m.action("finish").unwrap().command.clone().unwrap()
}

/// The record `id` of `effort` with these `fields`.
fn item(id: &str, fields: Value) -> Item {
    Item::new(id, "Ship the widget").with_fields(fields)
}

fn bad_input(input: &str, why: &'static str) -> ManifestError {
    ManifestError::BadInput {
        action: "finish".into(),
        input: input.into(),
        why,
    }
}

fn bad_args(why: &'static str) -> ManifestError {
    ManifestError::BadActionArgs {
        action: "finish".into(),
        why,
    }
}

/// `n` text inputs `i0`, `i1`, … .
fn text_inputs(n: usize) -> String {
    (0..n)
        .map(|k| format!("  {{ key = \"i{k}\", label = \"Input {k}\", type = \"text\" }},"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn an_action_is_read_with_its_command_binding() {
    assert_eq!((MAX_ACTIONS, MAX_SELECTION, ACTIONS_CONTRACT), (32, 50, 2));
    let m = parse(&work_finish()).unwrap();
    assert_eq!(m.actions().len(), 1);
    assert!(m.action("nope").is_none());
    let a = m.action("finish").unwrap();
    assert_eq!((a.id.as_str(), a.label.as_str()), ("finish", "Finish"));
    assert_eq!((a.effect, a.fulfilled_by_code()), (Effect::Local, false));
    assert_eq!(a.effect.name(), "local");
    assert!(a.inputs.is_empty());
    let to = a.applies_to.as_ref().unwrap();
    assert_eq!(
        (to.resources.as_slice(), to.scope),
        (&["effort".to_string()][..], Scope::Row)
    );
    assert_eq!(to.scope.name(), "row");
    let c = a.command.as_ref().unwrap();
    assert_eq!(c.name, "work");
    assert_eq!(c.args.len(), 5);
    assert_eq!(c.args[0], CommandArg::Word("finish".into()));
    assert_eq!(c.args[2], CommandArg::Word("{row.area}".into()));
    assert_eq!(
        c.args[3],
        CommandArg::Group(vec!["--task".into(), "{row.task}".into()])
    );
    assert_eq!(c.cwd.as_deref(), Some("{row.project_root}"));
    assert_eq!(
        (c.timeout_secs, c.refused_exit.as_slice(), c.output),
        (600, &[2][..], CommandOutput::Json)
    );

    // Without those keys: timeout_secs 60, refused_exit empty, output none,
    // cwd none.
    let text = change(
        &work_finish(),
        "cwd = \"{row.project_root}\"\ntimeout_secs = 600\nrefused_exit = [2]\noutput = \"json\"\n",
        "",
    );
    let c = command_of(&text);
    assert_eq!(
        (c.timeout_secs, c.refused_exit.as_slice(), c.output, c.cwd),
        (60, &[][..], CommandOutput::None, None)
    );
    // A remote action may have a command binding under contract 1 too.
    let text = change(&work_finish(), "effect = \"local\"", "effect = \"remote\"");
    let a = parse(&text).unwrap().action("finish").unwrap().clone();
    assert_eq!((a.effect, a.effect.name()), (Effect::Remote, "remote"));
    // The scope's words.
    for (word, scope) in [
        ("row", Scope::Row),
        ("selection", Scope::Selection),
        ("resource", Scope::Resource),
    ] {
        assert_eq!(scope.name(), word);
        let no_row = change(
            &finish_args(r#""finish""#),
            "cwd = \"{row.project_root}\"\n",
            "",
        );
        let text = change(&no_row, "scope = \"row\"", &format!("scope = \"{word}\""));
        let m = parse(&text).unwrap();
        assert_eq!(
            m.action("finish")
                .unwrap()
                .applies_to
                .as_ref()
                .unwrap()
                .scope,
            scope
        );
    }
    // An unknown enum value fails TOML deserialization; an unknown key is tolerated by
    // forward-compat parse (with ManifestNote::UnknownField) and refused by parse_strict.
    for (from, to) in [
        ("effect = \"local\"", "effect = \"elsewhere\""),
        ("scope = \"row\"", "scope = \"all\""),
        ("output = \"json\"", "output = \"text\""),
    ] {
        let err = parse(&change(&work_finish(), from, to)).unwrap_err();
        assert!(matches!(err, ManifestError::Toml { .. }), "{to}: {err:?}");
    }
    let extra = change(
        &work_finish(),
        "label = \"Finish\"",
        "label = \"Finish\"\nshell = true",
    );
    let m = parse(&extra).unwrap();
    assert!(m
        .notes()
        .iter()
        .any(|n| matches!(n, ManifestNote::UnknownField { path } if path == "actions[0].shell")));
    assert!(matches!(
        Manifest::parse_strict(&extra),
        Err(ManifestError::UnknownField { path }) if path == "actions[0].shell"
    ));
}

#[test]
fn a_binding_takes_no_key_it_does_not_know_and_an_action_needs_its_effect() {
    // The 1-based line of `needle`'s first place in `text`.
    let line_of = |text: &str, needle: &str| {
        let at = text.find(needle).expect("the needle is in the text");
        Some(text[..at].matches('\n').count() + 1)
    };
    // A binding cannot be given unknown keys under strict parsing: `parse` records
    // `ManifestNote::UnknownField` and `parse_strict` refuses with `UnknownField`.
    for (to, path) in [
        (
            "output = \"json\"\nshell = true\n",
            "actions[0].command.shell",
        ),
        (
            "output = \"json\"\n\n[actions.command.env]\nTOKEN = \"token\"\n",
            "actions[0].command.env",
        ),
    ] {
        let text = change(&work_finish(), "output = \"json\"\n", to);
        let m = parse(&text).unwrap();
        assert!(
            m.notes()
                .iter()
                .any(|n| matches!(n, ManifestNote::UnknownField { path: p } if p == path)),
            "{to}"
        );
        assert_eq!(
            Manifest::parse_strict(&text).unwrap_err(),
            ManifestError::UnknownField { path: path.into() },
            "{to}"
        );
    }
    // Nor is an action that does not say what it changes: none is assumed,
    // and the error points at the action that lacks it.
    let text = change(&work_finish(), "effect = \"local\"\n", "");
    assert_eq!(
        parse(&text).unwrap_err(),
        ManifestError::Toml {
            line: line_of(&text, "[[actions]]")
        }
    );
}

#[test]
fn a_manifest_without_actions_reads_as_before() {
    // Two manifests no task of this plan gives actions (GitHub's gets them
    // in Task 11).
    for text in [
        include_str!("fixtures/typed.toml"),
        include_str!("../../server/src/plugins/embedded/feedback.toml"),
    ] {
        assert!(Manifest::parse(text).unwrap().actions().is_empty());
    }
}

#[test]
fn one_action_may_apply_to_several_resources() {
    let text = r#"
id = "tracker"
name = "Tracker"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "work"
label = "Work"

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"

[[resources.fields]]
key = "assignee"
label = "Assignee"
type = "text"

[[resources]]
kind = "pull_request"
label = "Pull requests"
interval_secs = 300

[[resources.fields]]
key = "repository"
label = "Repository"
type = "text"

[[actions]]
id = "comment"
label = "Comment"
effect = "remote"
applies_to = { resource = ["issue", "pull_request"], scope = "row" }
inputs = [
  { key = "body", label = "Comment", type = "text", multiline = true, required = true },
]

[actions.command]
name = "work"
args = ["comment", "{row.repository}", "{row.id}"]
"#;
    let m = parse(text).unwrap();
    let to = m.action("comment").unwrap().applies_to.clone().unwrap();
    assert_eq!(to.resources, ["issue", "pull_request"]);
    // A field only one of them declares is no placeholder of the action.
    let err = parse(&change(text, "{row.repository}", "{row.assignee}")).unwrap_err();
    assert_eq!(
        err,
        ManifestError::BadActionArgs {
            action: "comment".into(),
            why: "a row placeholder names a field that not every resource the action applies to declares, or a tags field",
        }
    );
    // One kind in a list is the same as the kind alone.
    let one = parse(&work_finish()).unwrap();
    let listed = parse(&change(
        &work_finish(),
        "resource = \"effort\"",
        "resource = [\"effort\"]",
    ))
    .unwrap();
    assert_eq!(one, listed);

    // An action without applies_to is the plugin's own: it takes no row.
    let own = format!(
        r#"{WORK}
[[actions]]
id = "tidy"
label = "Tidy"
effect = "local"
inputs = [
  {{ key = "note", label = "Note", type = "text" }},
]

[actions.command]
name = "work"
args = ["tidy", "{{input.note}}"]
"#
    );
    let m = parse(&own).unwrap();
    let a = m.action("tidy").unwrap();
    assert!(a.applies_to.is_none());
    assert_eq!(
        parse(&change(&own, "{input.note}", "{row.id}")).unwrap_err(),
        ManifestError::BadActionArgs {
            action: "tidy".into(),
            why: "a row placeholder needs an action whose scope is row or selection",
        }
    );
}

#[test]
fn under_contract_1_an_action_needs_a_command_and_a_local_one_always_does() {
    // The design's declaration, on `effort`, without a binding.
    let comment = r#"
[[actions]]
id = "comment"
label = "Comment"
effect = "remote"
applies_to = { resource = "effort", scope = "row" }
inputs = [
  { key = "body", label = "Comment", type = "text", multiline = true, required = true },
]
"#;
    let err = parse(&format!("{WORK}{comment}")).unwrap_err();
    assert_eq!(
        err,
        ManifestError::ActionNeedsContract {
            action: "comment".into()
        }
    );
    assert_eq!(
        err.rule(),
        "an action fulfilled by the plugin's code needs contract 2"
    );
    // A local action without one, whatever the contract.
    let decl = &FINISH[..FINISH.find("[actions.command]").unwrap()];
    let err = parse(&format!("{WORK}{decl}")).unwrap_err();
    assert_eq!(
        err,
        ManifestError::LocalNeedsCommand {
            action: "finish".into()
        }
    );
    assert_eq!(err.rule(), "a local action must be fulfilled by a command");
}

/// Each rule `check_actions` applies, broken once, and what it gives.
fn cases() -> Vec<(String, ManifestError)> {
    let finish = work_finish();
    let note = r#"  { key = "note", label = "Note", type = "text" },"#;
    let state = |values: &str| {
        with_inputs(
            &finish,
            &format!(
                "  {{ key = \"state\", label = \"State\", type = \"enum\", values = [{values}] }},"
            ),
        )
    };
    let many_values = (0..65)
        .map(|n| format!("{{ value = \"v{n}\", label = \"V{n}\" }}"))
        .collect::<Vec<_>>()
        .join(", ");
    let thirty_three = (0..33)
        .map(|n| change(FINISH, "id = \"finish\"", &format!("id = \"finish{n}\"")))
        .collect::<String>();
    let seventeen_resources = (1..=16)
        .map(|n| {
            format!("\n[[resources]]\nkind = \"r{n}\"\nlabel = \"R{n}\"\ninterval_secs = 300\n")
        })
        .collect::<String>();
    let all_seventeen = (1..=16)
        .map(|n| format!("\"r{n}\""))
        .fold("\"effort\"".to_string(), |all, kind| {
            format!("{all}, {kind}")
        });
    let words = |n: usize| vec!["\"w\""; n].join(", ");
    let action = || "finish".to_string();
    vec![
        // The id, its uniqueness, the count and the label.
        (
            change(&finish, "id = \"finish\"", "id = \"Finish\""),
            ManifestError::BadActionId("Finish".into()),
        ),
        (
            change(&finish, "id = \"finish\"", "id = \"9lives\""),
            ManifestError::BadActionId("9lives".into()),
        ),
        (
            change(&finish, "id = \"finish\"", &format!("id = \"{}\"", "f".repeat(33))),
            ManifestError::BadActionId("f".repeat(33)),
        ),
        (
            format!("{finish}{FINISH}"),
            ManifestError::DuplicateAction("finish".into()),
        ),
        (
            format!("{WORK}{thirty_three}"),
            ManifestError::TooManyActions,
        ),
        (
            change(&finish, "label = \"Finish\"", "label = \" \""),
            ManifestError::BadText {
                field: "action \"finish\" label".into(),
                max: 128,
            },
        ),
        // What it applies to.
        (
            change(&finish, "resource = \"effort\"", "resource = \"nope\""),
            ManifestError::ActionResources { action: action() },
        ),
        (
            change(
                &finish,
                "resource = \"effort\"",
                "resource = [\"effort\", \"effort\"]",
            ),
            ManifestError::ActionResources { action: action() },
        ),
        (
            change(&finish, "resource = \"effort\"", "resource = []"),
            ManifestError::ActionResources { action: action() },
        ),
        (
            change(
                &format!("{WORK}{seventeen_resources}{FINISH}"),
                "resource = \"effort\"",
                &format!("resource = [{all_seventeen}]"),
            ),
            ManifestError::ActionResources { action: action() },
        ),
        // Its inputs.
        (
            with_inputs(
                &finish,
                r#"  { key = "Body", label = "Body", type = "text" },"#,
            ),
            bad_input(
                "Body",
                "its key is not a lower-case letter followed by up to 63 lower-case letters, digits or '_'",
            ),
        ),
        (
            with_inputs(&finish, &format!("{note}\n{note}")),
            bad_input("note", "its key is declared twice"),
        ),
        (
            with_inputs(&finish, &text_inputs(17)),
            ManifestError::TooManyInputs { action: action() },
        ),
        (
            with_inputs(
                &finish,
                r#"  { key = "note", label = "", type = "text" },"#,
            ),
            ManifestError::BadText {
                field: "action \"finish\" input \"note\" label".into(),
                max: 128,
            },
        ),
        (
            with_inputs(
                &finish,
                r#"  { key = "parent", label = "Parent", type = "ref" },"#,
            ),
            bad_input("parent", "an input cannot be a ref"),
        ),
        (
            with_inputs(
                &finish,
                r#"  { key = "note", label = "Note", type = "text", values = [{ value = "a", label = "A" }] },"#,
            ),
            bad_input("note", "only an enum input may list values"),
        ),
        (
            state(""),
            bad_input("state", "an enum input must list its values"),
        ),
        (
            state(&many_values),
            bad_input("state", "it lists more than 64 values"),
        ),
        (
            state("{ value = \"open\", label = \"Open\u{2028}Shut\" }"),
            ManifestError::BadText {
                field: "action \"finish\" input \"state\" value 1 label".into(),
                max: 128,
            },
        ),
        (
            state(r#"{ value = "open", label = "Open" }, { value = "open", label = "Again" }"#),
            bad_input("state", "it lists a value twice"),
        ),
        (
            state(r#"{ value = "open", label = "Open", tone = "ok" }"#),
            bad_input("state", "an input's value takes neither a tone nor a category"),
        ),
        (
            state(r#"{ value = "done", label = "Done", category = "done" }"#),
            bad_input("state", "an input's value takes neither a tone nor a category"),
        ),
        (
            with_inputs(
                &finish,
                r#"  { key = "count", label = "Count", type = "number", multiline = true },"#,
            ),
            bad_input("count", "only a text input may be multiline"),
        ),
        (
            with_inputs(
                &finish,
                r#"  { key = "area", label = "Area", type = "text", options_from = { resource = "nope" } },"#,
            ),
            bad_input(
                "area",
                "options_from names a resource the manifest does not declare",
            ),
        ),
        (
            with_inputs(
                &finish,
                r#"  { key = "count", label = "Count", type = "number", options_from = { resource = "effort" } },"#,
            ),
            bad_input(
                "count",
                "only a text input may take its options from a resource",
            ),
        ),
        // The binding.
        (
            change(
                &finish,
                "[actions.command]\nname = \"work\"",
                "[actions.command]\nname = \"nope\"",
            ),
            ManifestError::ActionUnknownCommand { action: action() },
        ),
        (
            change(&finish, "\"{row.area}\"", "\"--area={row.area}\""),
            bad_args("an argument holding { or } is not exactly one placeholder"),
        ),
        (
            change(&finish, "\"{row.area}\"", "\"{row.area}{row.task}\""),
            bad_args("an argument holding { or } is not exactly one placeholder"),
        ),
        (
            change(&finish, "\"{row.area}\"", "\"{work.area}\""),
            bad_args("an argument holding { or } is not exactly one placeholder"),
        ),
        (
            change(&finish, "\"{row.area}\"", "\"{row.nope}\""),
            bad_args("a row placeholder names a field that not every resource the action applies to declares, or a tags field"),
        ),
        (
            change(&finish, "\"{row.area}\"", "\"{row.labels}\""),
            bad_args("a row placeholder names a field that not every resource the action applies to declares, or a tags field"),
        ),
        (
            change(&finish, "\"{row.area}\"", "\"{input.nope}\""),
            bad_args("an input placeholder names an input the action does not take, a tags input or a multiline one"),
        ),
        (
            change(
                &with_inputs(
                    &finish,
                    r#"  { key = "note", label = "Note", type = "text", multiline = true },"#,
                ),
                "\"{row.area}\"",
                "\"{input.note}\"",
            ),
            bad_args("an input placeholder names an input the action does not take, a tags input or a multiline one"),
        ),
        (
            change(
                &with_inputs(
                    &finish,
                    r#"  { key = "tags", label = "Tags", type = "tags" },"#,
                ),
                "\"{row.area}\"",
                "\"{input.tags}\"",
            ),
            bad_args("an input placeholder names an input the action does not take, a tags input or a multiline one"),
        ),
        (
            change(&finish, "scope = \"row\"", "scope = \"resource\""),
            bad_args("a row placeholder needs an action whose scope is row or selection"),
        ),
        (
            change(&finish, r#"["--task", "{row.task}"]"#, "[]"),
            bad_args("a group is empty"),
        ),
        // A group's members count toward the 64: 63 words and a group of
        // two are 65.
        (
            finish_args(&format!(r#"{}, ["--task", "{{row.task}}"]"#, words(63))),
            bad_args("there are more than 64 arguments, counting each member of a group"),
        ),
        (
            finish_args(&format!("[{}]", words(65))),
            bad_args("there are more than 64 arguments, counting each member of a group"),
        ),
        (
            finish_args(&format!("\"{}\"", "x".repeat(513))),
            bad_args("a word or a group member is empty, longer than 512 characters or holds a hidden character"),
        ),
        (
            finish_args("\"\""),
            bad_args("a word or a group member is empty, longer than 512 characters or holds a hidden character"),
        ),
        (
            change(&finish, "\"--task\"", "\"--ta\u{200b}sk\""),
            bad_args("a word or a group member is empty, longer than 512 characters or holds a hidden character"),
        ),
        (
            change(&finish, "cwd = \"{row.project_root}\"", "cwd = \"relative/dir\""),
            ManifestError::BadActionCwd { action: action() },
        ),
        (
            change(&finish, "cwd = \"{row.project_root}\"", "cwd = \"{row.area}/x\""),
            ManifestError::BadActionCwd { action: action() },
        ),
        (
            change(&finish, "cwd = \"{row.project_root}\"", "cwd = \"/path/{row.area}\""),
            ManifestError::BadActionCwd { action: action() },
        ),
        (
            change(&finish, "cwd = \"{row.project_root}\"", "cwd = \"{row.labels}\""),
            ManifestError::BadActionCwd { action: action() },
        ),
        (
            change(&finish, "cwd = \"{row.project_root}\"", "cwd = \"/path/to\\nx\""),
            ManifestError::BadActionCwd { action: action() },
        ),
        (
            change(
                &finish,
                "cwd = \"{row.project_root}\"",
                &format!("cwd = \"/{}\"", "x".repeat(1024)),
            ),
            ManifestError::BadActionCwd { action: action() },
        ),
        (
            change(&finish, "timeout_secs = 600", "timeout_secs = 0"),
            ManifestError::ActionTimeout {
                action: action(),
                secs: 0,
            },
        ),
        (
            change(&finish, "timeout_secs = 600", "timeout_secs = 1801"),
            ManifestError::ActionTimeout {
                action: action(),
                secs: 1801,
            },
        ),
        (
            change(&finish, "refused_exit = [2]", "refused_exit = [0]"),
            ManifestError::ActionExitCodes { action: action() },
        ),
        (
            change(&finish, "refused_exit = [2]", "refused_exit = [2, 2]"),
            ManifestError::ActionExitCodes { action: action() },
        ),
        (
            change(&finish, "refused_exit = [2]", "refused_exit = [256]"),
            ManifestError::ActionExitCodes { action: action() },
        ),
    ]
}

#[test]
fn each_rule_an_action_breaks_refuses_the_manifest() {
    for (text, expected) in cases() {
        assert_eq!(parse(&text).unwrap_err(), expected, "{text}");
    }
}

#[test]
fn the_limits_themselves_are_allowed() {
    let finish = work_finish();
    let thirty_two = (0..32)
        .map(|n| change(FINISH, "id = \"finish\"", &format!("id = \"finish{n}\"")))
        .collect::<String>();
    // 62 words and a group of two: 64 arguments in all.
    let words = vec!["\"w\""; 62].join(", ");
    let fifteen_resources = (1..=15)
        .map(|n| {
            format!("\n[[resources]]\nkind = \"r{n}\"\nlabel = \"R{n}\"\ninterval_secs = 300\n")
        })
        .collect::<String>();
    let all_sixteen = (1..=15)
        .map(|n| format!("\"r{n}\""))
        .fold("\"effort\"".to_string(), |all, kind| {
            format!("{all}, {kind}")
        });
    let sixty_four_values = (0..64)
        .map(|n| format!("{{ value = \"v{n}\", label = \"V{n}\" }}"))
        .collect::<Vec<_>>()
        .join(", ");
    for text in [
        format!("{WORK}{thirty_two}"),
        // The fifteen declare no field, so the binding names none.
        change(
            &change(
                &change(
                    &format!("{WORK}{fifteen_resources}{FINISH}"),
                    "resource = \"effort\"",
                    &format!("resource = [{all_sixteen}]"),
                ),
                ARGS,
                r#"args = ["finish", "{row.id}"]"#,
            ),
            "cwd = \"{row.project_root}\"\n",
            "",
        ),
        with_inputs(
            &finish,
            &format!(
                "  {{ key = \"state\", label = \"State\", type = \"enum\", values = [{sixty_four_values}] }},"
            ),
        ),
        change(
            &finish,
            "cwd = \"{row.project_root}\"",
            &format!("cwd = \"/{}\"", "é".repeat(1023)),
        ),
        change(
            &finish,
            "id = \"finish\"",
            &format!("id = \"f{}\"", "-_9".repeat(10) + "x"),
        ),
        with_inputs(&finish, &text_inputs(16)),
        finish_args(&format!(r#"{words}, ["--task", "{{row.task}}"]"#)),
        finish_args(&format!("\"{}\"", "é".repeat(512))),
        change(
            &finish,
            "cwd = \"{row.project_root}\"",
            "cwd = \"/path/to/project\"",
        ),
        change(
            &finish,
            "cwd = \"{row.project_root}\"",
            "cwd = \"{row.id}\"",
        ),
        change(&finish, "timeout_secs = 600", "timeout_secs = 1"),
        change(&finish, "timeout_secs = 600", "timeout_secs = 1800"),
        change(&finish, "refused_exit = [2]", "refused_exit = [1, 255]"),
        change(&finish, "scope = \"row\"", "scope = \"selection\""),
        // `{` and `}` in a word that is a placeholder; elsewhere none.
        finish_args(r#""{row.id}", "{row.title}", "{row.url}", "{row.updated_at}""#),
        with_inputs(
            &finish,
            r#"  { key = "area", label = "Area", type = "text", options_from = { resource = "effort" } },"#,
        ),
        with_inputs(
            &finish,
            r#"  { key = "state", label = "State", type = "enum", values = [{ value = "open", label = "Open" }] },"#,
        ),
    ] {
        if let Err(e) = parse(&text) {
            panic!("{e:?}: {text}");
        }
    }
}

#[test]
fn each_refusal_has_a_rule_that_quotes_nothing() {
    let action = || "finish".to_string();
    for (e, rule) in [
        (
            ManifestError::BadActionId("Finish".into()),
            "an action id is not valid",
        ),
        (
            ManifestError::DuplicateAction("finish".into()),
            "an action id is declared twice",
        ),
        (
            ManifestError::TooManyActions,
            "the plugin declares more than 32 actions",
        ),
        (
            ManifestError::ActionResources { action: action() },
            "an action's applies_to names no resource, one twice, more than 16, or one the plugin does not declare",
        ),
        (
            ManifestError::TooManyInputs { action: action() },
            "an action takes more than 16 inputs",
        ),
        (
            bad_input("note", "its key is declared twice"),
            "an action's input is not valid",
        ),
        (
            ManifestError::LocalNeedsCommand { action: action() },
            "a local action must be fulfilled by a command",
        ),
        (
            ManifestError::ActionNeedsContract { action: action() },
            "an action fulfilled by the plugin's code needs contract 2",
        ),
        (
            ManifestError::ActionUnknownCommand { action: action() },
            "an action names a command the plugin does not declare",
        ),
        (
            bad_args("a group is empty"),
            "an action's command arguments are not valid",
        ),
        (
            ManifestError::BadActionCwd { action: action() },
            "an action's command directory is neither one placeholder the action can fill nor a plain absolute path of at most 1024 characters",
        ),
        (
            ManifestError::ActionTimeout {
                action: action(),
                secs: 0,
            },
            "an action's command timeout is outside 1 to 1800 seconds",
        ),
        (
            ManifestError::ActionExitCodes { action: action() },
            "an action's refused exit codes must be 1 to 255, each once",
        ),
    ] {
        assert_eq!(e.rule(), rule, "{e:?}");
        assert!(!rule.contains("finish") && !rule.contains("note"), "{rule}");
        // The full message names the action, as the others name keys.
        let shown = e.to_string().to_lowercase();
        assert!(
            shown.contains("finish") || matches!(e, ManifestError::TooManyActions),
            "{shown}"
        );
    }
    // The directory's full message says what a usable one is.
    assert_eq!(
        ManifestError::BadActionCwd { action: action() }.to_string(),
        "action \"finish\": [actions.command] cwd must be exactly one placeholder the action can fill, or a plain absolute path of at most 1024 characters"
    );
}

#[test]
fn arguments_are_whole_values_and_a_group_without_one_is_left_out() {
    let c = finish();
    let row = item(
        "e1",
        json!({"area": "alpha beta", "task": "t-1", "project_root": "/path/to/project"}),
    );
    assert_eq!(
        c.args_for(Some(&row), &json!({})).unwrap(),
        ["finish", "--area", "alpha beta", "--task", "t-1", "--json"]
    );
    assert_eq!(
        c.cwd_for(Some(&row), &json!({})).unwrap().as_deref(),
        Some("/path/to/project")
    );
    let row = item(
        "e1",
        json!({"area": "alpha", "task": "", "project_root": "rel/dir"}),
    );
    assert_eq!(
        c.args_for(Some(&row), &json!({})).unwrap(),
        ["finish", "--area", "alpha", "--json"]
    );
    // A directory the record gives must be absolute: a relative one
    // refuses the run, naming the placeholder and never the value.
    assert_eq!(
        c.cwd_for(Some(&row), &json!({})).unwrap_err(),
        ArgError::NotAbsolute("{row.project_root}".into())
    );
    // A group whose placeholder is missing, null or a list is left out too;
    // a directory without a value refuses the run.
    for task in [json!(null), json!(["t-1"]), json!({"t": 1})] {
        let row = item("e1", json!({"area": "alpha", "task": task}));
        assert_eq!(
            c.args_for(Some(&row), &json!({})).unwrap(),
            ["finish", "--area", "alpha", "--json"],
            "{task}"
        );
        assert_eq!(
            c.cwd_for(Some(&row), &json!({})).unwrap_err(),
            ArgError::NoValue("{row.project_root}".into())
        );
    }
    for no_value in [json!(""), json!(null), json!(["/path/to/project"])] {
        let row = item("e1", json!({"area": "alpha", "project_root": no_value}));
        assert_eq!(
            c.cwd_for(Some(&row), &json!({})).unwrap_err(),
            ArgError::NoValue("{row.project_root}".into()),
            "{no_value}"
        );
    }

    // The record's own members, the values of each JSON type, and an input.
    let text = with_inputs(
        &finish_args(
            r#""{row.id}", "{row.title}", "{row.url}", "{row.updated_at}", "{row.area}", "{input.note}""#,
        ),
        r#"  { key = "note", label = "Note", type = "text" },"#,
    );
    let c = command_of(&text);
    let mut row = item("e-7", json!({"area": 7}));
    row.url = Some("https://example.com/efforts/7".into());
    row.updated_at = Some("2026-01-02T03:04:05.678+01:00".parse().unwrap());
    assert_eq!(
        c.args_for(Some(&row), &json!({"note": "a note; rm -rf /"}))
            .unwrap(),
        [
            "e-7",
            "Ship the widget",
            "https://example.com/efforts/7",
            "2026-01-02T02:04:05Z",
            "7",
            "a note; rm -rf /",
        ]
    );
    let only_area = command_of(&finish_args(r#""{row.area}""#));
    for (area, shown) in [
        (json!(7), "7"),
        (json!(7.0), "7"),
        (json!(1.5), "1.5"),
        (
            json!(18_446_744_073_709_551_615_u64),
            "18446744073709551615",
        ),
        (json!(true), "true"),
        (json!(false), "false"),
        (json!("a b  c"), "a b  c"),
        (json!("--"), "--"),
    ] {
        let row = item("e1", json!({ "area": area }));
        let args = only_area.args_for(Some(&row), &json!({}));
        if shown.starts_with('-') {
            assert_eq!(
                args.unwrap_err(),
                ArgError::LeadingDash("{row.area}".into())
            );
        } else {
            assert_eq!(args.unwrap(), [shown], "{area}");
        }
    }
    // Without a record, a row placeholder has no value.
    let id_only = command_of(&finish_args(r#""{row.id}""#));
    assert_eq!(
        id_only.args_for(None, &json!({})).unwrap_err(),
        ArgError::NoValue("{row.id}".into())
    );
    // A word that only looks like a placeholder in an unchecked binding is
    // kept as it is, never read again.
    let mut odd = only_area.clone();
    odd.args = vec![CommandArg::Word("--area={row.area}".into())];
    let row = item("e1", json!({"area": "{row.id}"}));
    assert_eq!(
        odd.args_for(Some(&row), &json!({})).unwrap(),
        ["--area={row.area}"]
    );
    assert_eq!(
        only_area.args_for(Some(&row), &json!({})).unwrap(),
        ["{row.id}"]
    );

    // A literal directory, and none.
    let literal = command_of(&change(
        &work_finish(),
        "cwd = \"{row.project_root}\"",
        "cwd = \"/path/to/project\"",
    ));
    assert_eq!(
        literal.cwd_for(None, &json!({})).unwrap().as_deref(),
        Some("/path/to/project")
    );
    let none = command_of(&change(
        &work_finish(),
        "cwd = \"{row.project_root}\"\n",
        "",
    ));
    assert_eq!(none.cwd_for(Some(&row), &json!({})).unwrap(), None);
}

#[test]
fn a_value_that_could_be_an_option_or_breaks_a_line_refuses_the_run() {
    let c = finish();
    for (area, expected) in [
        ("-rf", ArgError::LeadingDash("{row.area}".into())),
        ("--force", ArgError::LeadingDash("{row.area}".into())),
        ("a\nb", ArgError::Unsafe("{row.area}".into())),
        ("a\rb", ArgError::Unsafe("{row.area}".into())),
        ("a\0b", ArgError::Unsafe("{row.area}".into())),
        ("a\u{85}b", ArgError::Unsafe("{row.area}".into())),
        ("a\u{2028}b", ArgError::Unsafe("{row.area}".into())),
        ("a\u{2029}b", ArgError::Unsafe("{row.area}".into())),
    ] {
        let err = c
            .args_for(Some(&item("e1", json!({"area": area}))), &json!({}))
            .unwrap_err();
        assert_eq!(err, expected);
        assert!(!err.to_string().contains(area), "{err}");
    }
    assert_eq!(
        c.args_for(Some(&item("e1", json!({}))), &json!({}))
            .unwrap_err(),
        ArgError::NoValue("{row.area}".into())
    );
    assert_eq!(
        c.args_for(Some(&item("e1", json!({"area": ""}))), &json!({}))
            .unwrap_err(),
        ArgError::NoValue("{row.area}".into())
    );
    // A group with every value is checked as a word is.
    let row = item("e1", json!({"area": "a", "task": "-x"}));
    assert_eq!(
        c.args_for(Some(&row), &json!({})).unwrap_err(),
        ArgError::LeadingDash("{row.task}".into())
    );
    // A negative number begins with "-".
    let row = item("e1", json!({"area": -3}));
    assert_eq!(
        c.args_for(Some(&row), &json!({})).unwrap_err(),
        ArgError::LeadingDash("{row.area}".into())
    );
    // An input's value too.
    let text = with_inputs(
        &change(&work_finish(), "\"{row.area}\"", "\"{input.note}\""),
        r#"  { key = "note", label = "Note", type = "text" },"#,
    );
    let c = command_of(&text);
    let row = item("e1", json!({}));
    assert_eq!(
        c.args_for(Some(&row), &json!({"note": "-n"})).unwrap_err(),
        ArgError::LeadingDash("{input.note}".into())
    );
    assert_eq!(
        c.args_for(Some(&row), &json!({})).unwrap_err(),
        ArgError::NoValue("{input.note}".into())
    );
    // The directory: a line break or a NUL refuses; a leading "-" is a
    // relative path, which refuses too.
    let c = finish();
    let row = item("e1", json!({"area": "a", "project_root": "/path/to\nx"}));
    assert_eq!(
        c.cwd_for(Some(&row), &json!({})).unwrap_err(),
        ArgError::Unsafe("{row.project_root}".into())
    );
    let row = item("e1", json!({"area": "a", "project_root": "/path\0/to"}));
    assert_eq!(
        c.cwd_for(Some(&row), &json!({})).unwrap_err(),
        ArgError::Unsafe("{row.project_root}".into())
    );
    for relative in ["-rf", "rel/dir", "./here", "~/project", "C:\\project"] {
        let row = item("e1", json!({"area": "a", "project_root": relative}));
        assert_eq!(
            c.cwd_for(Some(&row), &json!({})).unwrap_err(),
            ArgError::NotAbsolute("{row.project_root}".into()),
            "{relative}"
        );
    }
    // The four sentences, each naming the placeholder only.
    assert_eq!(
        ArgError::NotAbsolute("{row.project_root}".into()).to_string(),
        "{row.project_root} is not an absolute path"
    );
    assert_eq!(
        ArgError::NoValue("{row.area}".into()).to_string(),
        "{row.area} has no value"
    );
    assert_eq!(
        ArgError::LeadingDash("{row.area}".into()).to_string(),
        "{row.area} begins with \"-\", so it could be read as an option"
    );
    assert_eq!(
        ArgError::Unsafe("{row.area}".into()).to_string(),
        "{row.area} holds a NUL or a line break"
    );
}

/// FINISH taking an input of each kind.
fn comment() -> ActionDecl {
    let inputs = r#"
  { key = "body", label = "Comment", type = "text", multiline = true, required = true },
  { key = "title", label = "Title", type = "text" },
  { key = "count", label = "Count", type = "number" },
  { key = "state", label = "State", type = "enum", values = [{ value = "open", label = "Open" }, { value = "closed", label = "Closed" }] },
  { key = "when", label = "When", type = "datetime" },
  { key = "labels", label = "Labels", type = "tags" },
  { key = "page", label = "Page", type = "link" },
  { key = "done", label = "Done", type = "bool" },"#;
    let m = parse(&with_inputs(&work_finish(), inputs)).unwrap();
    m.action("finish").unwrap().clone()
}

#[test]
fn inputs_are_checked_against_their_declarations() {
    let a = comment();
    assert_eq!(
        a.check_inputs(&json!({"body": "x\ny", "extra": 1}))
            .unwrap_err(),
        InputError::Unknown
    );
    assert_eq!(
        a.check_inputs(&json!({"body": "x\ny"})).unwrap(),
        json!({"body": "x\ny"})
    );
    assert_eq!(
        a.check_inputs(&json!({})).unwrap_err(),
        InputError::Missing("body".into())
    );
    for body in [json!(null), json!("")] {
        assert_eq!(
            a.check_inputs(&json!({ "body": body })).unwrap_err(),
            InputError::Missing("body".into())
        );
    }
    for title in ["a\nb", "a\rb", "a\u{85}b", "a\u{2028}b", "a\u{2029}b"] {
        assert_eq!(
            a.check_inputs(&json!({"body": "x", "title": title}))
                .unwrap_err(),
            InputError::LineBreak("title".into())
        );
    }
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "state": "gone"}))
            .unwrap_err(),
        InputError::NotListed("state".into())
    );
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "state": 1}))
            .unwrap_err(),
        InputError::NotListed("state".into())
    );
    assert_eq!(
        a.check_inputs(&json!({"body": "x".repeat(65_537)}))
            .unwrap_err(),
        InputError::TooLong("body".into())
    );
    assert!(a.check_inputs(&json!({"body": "x".repeat(65_536)})).is_ok());
    let wrong = |key: &str, expected| InputError::WrongType {
        key: key.into(),
        expected,
    };
    for (given, expected) in [
        (json!({"body": 1}), wrong("body", FieldType::Text)),
        (
            json!({"body": "x", "count": "7"}),
            wrong("count", FieldType::Number),
        ),
        (
            json!({"body": "x", "when": "yesterday"}),
            wrong("when", FieldType::Datetime),
        ),
        (
            json!({"body": "x", "labels": "bug"}),
            wrong("labels", FieldType::Tags),
        ),
        (
            json!({"body": "x", "labels": ["bug", 1]}),
            wrong("labels", FieldType::Tags),
        ),
        (
            json!({"body": "x", "page": "javascript:x"}),
            wrong("page", FieldType::Link),
        ),
        (
            json!({"body": "x", "page": "https://exa mple.com"}),
            wrong("page", FieldType::Link),
        ),
        (
            json!({"body": "x", "done": "yes"}),
            wrong("done", FieldType::Bool),
        ),
    ] {
        assert_eq!(a.check_inputs(&given).unwrap_err(), expected, "{given}");
    }
    let fifty_one = vec!["bug"; 51];
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "labels": fifty_one}))
            .unwrap_err(),
        InputError::TooLong("labels".into())
    );
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "labels": ["é".repeat(129)]}))
            .unwrap_err(),
        InputError::TooLong("labels".into())
    );
    let long_link = format!("https://example.com/{}", "p".repeat(4096));
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "page": long_link}))
            .unwrap_err(),
        InputError::TooLong("page".into())
    );
    let longest_link = format!("https://example.com/{}", "p".repeat(4096 - 20));
    assert_eq!(longest_link.len(), 4096);
    assert!(a
        .check_inputs(&json!({"body": "x", "page": longest_link}))
        .is_ok());
    assert_eq!(
        a.check_inputs(&json!([])).unwrap_err(),
        InputError::NotAnObject
    );

    // Each kind's value, given well, is kept as it was given.
    let given = json!({
        "body": "first line\nsecond line",
        "title": "One line",
        "count": 7,
        "state": "closed",
        "when": "2026-01-02T03:04:05+01:00",
        "labels": vec!["é".repeat(128); 50],
        "page": "https://example.com/efforts/7",
        "done": false,
    });
    assert_eq!(a.check_inputs(&given).unwrap(), given);
    // An input that is not required may be left out or null.
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "title": null}))
            .unwrap(),
        json!({"body": "x", "title": null})
    );

    // The inputs together are at most 256 KiB as compact JSON.
    let m = parse(&with_inputs(&work_finish(), &text_inputs(5))).unwrap();
    let five = m.action("finish").unwrap();
    let big = "x".repeat(65_536);
    let all: serde_json::Map<String, Value> =
        (0..5).map(|k| (format!("i{k}"), json!(big))).collect();
    assert_eq!(
        five.check_inputs(&Value::Object(all.clone())).unwrap_err(),
        InputError::TooLarge
    );
    let three: serde_json::Map<String, Value> = all.into_iter().take(3).collect();
    assert!(five.check_inputs(&Value::Object(three)).is_ok());

    // The sentences, each naming a declared input at most, never a value
    // or a key the caller sent.
    for (e, text) in [
        (InputError::NotAnObject, "inputs must be an object"),
        (InputError::Unknown, "an input is not one this action takes"),
        (
            InputError::Missing("body".into()),
            "input \"body\" is required",
        ),
        (
            wrong("count", FieldType::Number),
            "input \"count\" must be number",
        ),
        (
            wrong("when", FieldType::Datetime),
            "input \"when\" must be datetime",
        ),
        (
            InputError::NotListed("state".into()),
            "input \"state\" must be one of its listed values",
        ),
        (
            InputError::TooLong("body".into()),
            "input \"body\" is too long",
        ),
        (
            InputError::LineBreak("title".into()),
            "input \"title\" is one line: it may not hold a line break",
        ),
        (InputError::TooLarge, "the inputs are larger than 256 KiB"),
    ] {
        assert_eq!(e.to_string(), text);
    }
}

#[test]
fn for_no_value_an_optional_input_is_left_out_or_null() {
    let a = comment();
    // An empty text is a text, kept as given.
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "title": ""})).unwrap(),
        json!({"body": "x", "title": ""})
    );
    // An empty value of a number, a date, a link or a choice is refused by
    // its kind.
    let wrong = |key: &str, expected| InputError::WrongType {
        key: key.into(),
        expected,
    };
    for (given, expected) in [
        (
            json!({"body": "x", "count": ""}),
            wrong("count", FieldType::Number),
        ),
        (
            json!({"body": "x", "when": ""}),
            wrong("when", FieldType::Datetime),
        ),
        (
            json!({"body": "x", "page": ""}),
            wrong("page", FieldType::Link),
        ),
        (
            json!({"body": "x", "state": ""}),
            InputError::NotListed("state".into()),
        ),
    ] {
        assert_eq!(a.check_inputs(&given).unwrap_err(), expected, "{given}");
    }
    // Left out or null, each is no value.
    let none = json!({"body": "x", "count": null, "when": null, "page": null, "state": null});
    assert_eq!(a.check_inputs(&none).unwrap(), none);
    assert_eq!(
        a.check_inputs(&json!({"body": "x"})).unwrap(),
        json!({"body": "x"})
    );
}

#[test]
fn a_required_text_of_only_white_space_is_missing_and_one_with_content_is_kept_as_given() {
    let a = comment();
    // Blank by a plan summary's rule: white space and hidden characters
    // only, a lone zero-width space included.
    for body in [
        " ",
        "   ",
        " \t\n\r\n ",
        "\u{a0}\u{3000}",
        "\u{200b}",
        " \u{200b}\u{202e} ",
    ] {
        assert_eq!(
            a.check_inputs(&json!({ "body": body })).unwrap_err(),
            InputError::Missing("body".into()),
            "{body:?}"
        );
    }
    for body in ["  hi  ", "\n first line\n\n", " . "] {
        assert_eq!(
            a.check_inputs(&json!({ "body": body })).unwrap(),
            json!({ "body": body }),
            "{body:?}"
        );
    }
    // A text that is not required is a text, blank or not.
    assert_eq!(
        a.check_inputs(&json!({"body": "x", "title": "   "}))
            .unwrap(),
        json!({"body": "x", "title": "   "})
    );
}

#[test]
fn a_code_fulfilled_action_loads_under_contract_2() {
    // The design's declaration, on `effort`, without a binding.
    let comment = r#"
[[actions]]
id = "comment"
label = "Comment"
effect = "remote"
applies_to = { resource = "effort", scope = "row" }
inputs = [
  { key = "body", label = "Comment", type = "text", multiline = true, required = true },
]
"#;
    let one = format!("{WORK}{comment}");
    assert_eq!(
        parse(&one).unwrap_err(),
        ManifestError::ActionNeedsContract {
            action: "comment".into()
        }
    );
    let two = change(&one, "contract = 1", "contract = 2");
    let m = parse(&two).unwrap();
    assert_eq!(m.contract(), ACTIONS_CONTRACT);
    let a = m.action("comment").unwrap();
    assert!(a.fulfilled_by_code() && a.command.is_none());
    assert_eq!(a.effect, Effect::Remote);
    // A local action still needs a command under contract 2.
    let decl = &FINISH[..FINISH.find("[actions.command]").unwrap()];
    let local = change(&format!("{WORK}{decl}"), "contract = 1", "contract = 2");
    assert_eq!(
        parse(&local).unwrap_err(),
        ManifestError::LocalNeedsCommand {
            action: "finish".into()
        }
    );
    // A command binding loads under contract 2 as under contract 1.
    let bound = change(&work_finish(), "contract = 1", "contract = 2");
    assert_eq!(
        parse(&bound).unwrap().action("finish"),
        parse(&work_finish()).unwrap().action("finish")
    );
}
