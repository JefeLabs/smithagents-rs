//! What the Settings pane's Secrets section says, from the daemon's secrets
//! overview: every origin and state as the design names them, a row per
//! variable and per plugin's secret, the file's line while it cannot be
//! used, the sign-in line of each agent program a variable assigns, the
//! daemon's warning as it says it, the form's choices and what it sends,
//! and a refusal's sentence. Every text of the daemon is shown cleaned and
//! cut; what goes back to it is its text as it came.

mod common;

use common::secrets::{
    api_error, command, daemon_variable, design_overview, env, plugin_command, prov,
    unusable_overview, variable, warned_overview, DAEMON_WARNING, FILE_SENTENCE,
};
use smithagents_app::link::LinkError;
use smithagents_app::secrets_vm::*;
use smithagents_client::ClientError;
use smithagents_core::secrets::{FileState, PointerInput, SecretOrigin, SecretState, UnusedEntry};

#[test]
fn the_section_s_texts_are_the_design_s_word_for_word() {
    for (text, design) in [
        (
            SECRETS_INTRO,
            "SmithAgents keeps no secret. Each row is a pointer the daemon follows when the secret \
             is needed: a variable, a command, or a reference a provider resolves.",
        ),
        (CHECK_NOW_LABEL, "Check now"),
        (CHECKING_LABEL, "Checking…"),
        (
            CHECK_GOES_ON_TEXT,
            "The daemon is still checking: each row changes as its state is found.",
        ),
        (FILE_UNUSABLE_TAIL, ". Nothing resolves until it is fixed."),
        (
            FILE_STOPS_AGENTS,
            "A mistake in a plugin's table stops every agent's messages, starts and polish passes \
             until it is fixed.",
        ),
        (
            NOT_SAID_YET_TEXT,
            "The daemon has not said where its secrets point yet.",
        ),
        (AGENT_ENV_CAPTION, "Agent environment"),
        (
            AGENT_ENV_HELP,
            "Variables every agent's process is given, on top of the daemon's own environment.",
        ),
        (
            INHERITED_NOT_MASKED,
            "A value an agent only inherited is not masked.",
        ),
        (
            NO_WALL,
            "Workspaces on one computer are no wall between their agents.",
        ),
        (NO_VARIABLES_TEXT, "No variables."),
        (
            VARIABLES_UNREADABLE_TEXT,
            "The variables cannot be listed while secrets.toml cannot be used.",
        ),
        (ADD_VARIABLE_LABEL, "Add variable"),
        (NO_PLUGIN_SECRETS_TEXT, "No plugin declares a secret."),
        (PROVIDERS_CAPTION, "Providers"),
        (CHANGE_LABEL, "Change"),
        (REMOVE_LABEL, "Remove"),
        (NAME_LABEL, "Name"),
        (NAME_PLACEHOLDER, "GH_TOKEN"),
        (POINTS_TO_LABEL, "Points to"),
        (VARIABLE_CHOICE_LABEL, "A variable of the daemon"),
        (VARIABLE_NAME_LABEL, "Variable name"),
        (VARIABLE_NAME_PLACEHOLDER, "SMITHAGENTS_SECRET_WORK_NPM"),
        (
            COMMAND_BY_HAND_NOTE,
            "A command is written in secrets.toml on the daemon's machine.",
        ),
        (
            REMOTE_VARIABLE_NOTE,
            "This daemon runs on another machine: the variables you set for the app on this \
             computer do not reach it.",
        ),
        (SAVE_LABEL, "Save"),
        (CANCEL_LABEL, "Cancel"),
        (
            POINTER_NOT_AS_TYPED,
            "That text cannot be shown as typed: it holds a line break, a hidden character or \
             repeated spaces, or it is too long. Type it again.",
        ),
    ] {
        assert_eq!(text, design);
    }
}

#[test]
fn every_origin_and_state_reads_as_the_design_says() {
    let providers = design_overview().providers;
    for (origin, text) in [
        (SecretOrigin::None, "Nothing"),
        (
            env("SMITHAGENTS_SECRET_WORK_NPM"),
            "Variable SMITHAGENTS_SECRET_WORK_NPM",
        ),
        (
            command("/opt/homebrew/bin/gh", 2),
            "Command /opt/homebrew/bin/gh (2 arguments)",
        ),
        (command("/bin/x", 1), "Command /bin/x (1 argument)"),
        (command("/bin/x", 0), "Command /bin/x (no arguments)"),
        (
            prov("fake-vault", "team/jira-token"),
            "Fake Vault: team/jira-token",
        ),
        (prov("gone-vault", "team/x"), "gone-vault: team/x"),
        (
            daemon_variable("SMITHAGENTS_SECRET_GITHUB__TOKEN"),
            "Variable SMITHAGENTS_SECRET_GITHUB__TOKEN",
        ),
        (plugin_command("gh", "GitHub CLI"), "GitHub CLI (gh)"),
        // What the daemon says is cleaned: a hidden character is a space.
        (prov("fake-vault", "team/\u{202e}x"), "Fake Vault: team/ x"),
        (command("/bin/\u{200b}x", 1), "Command /bin/ x (1 argument)"),
    ] {
        assert_eq!(origin_text(&origin, &providers), text, "{origin:?}");
    }
    use SecretState::*;
    for (state, label, token) in [
        (Unchecked, "Not checked", "muted-foreground"),
        (Ok, "Resolves", "status-ok"),
        (NotSet, "Not set", "status-warn"),
        (Empty, "Empty", "status-warn"),
        (SignedOut, "Not signed in", "status-warn"),
        (Unavailable, "Unavailable", "status-error"),
        (Failed, "Failed", "status-error"),
    ] {
        assert_eq!(
            (state_label(state), state_tone(state).token()),
            (label, token)
        );
    }
}

#[test]
fn the_section_s_rows_and_lines_come_from_the_overview() {
    let vm = secrets_vm(&design_overview());
    assert_eq!((vm.file_line.as_deref(), vm.file_unusable), (None, false));
    assert_eq!(
        vm.unused_line.as_deref(),
        Some("secrets.toml has entries nothing uses: gihub.token.")
    );
    assert_eq!(vm.providers, ["Fake Vault: ready"]);
    let gh = &vm.variables[0];
    assert_eq!(
        (gh.title.as_str(), gh.origin.as_str(), gh.state, gh.tone),
        (
            "GH_TOKEN",
            "Fake Vault: team/github-token",
            "Not signed in",
            StateTone::Warn
        )
    );
    assert_eq!(gh.message.as_deref(), Some("Fake Vault is not signed in"));
    assert_eq!((gh.warning.as_deref(), gh.removable), (None, true));
    assert_eq!(
        gh.prefill,
        Some(PointerInput::Provider {
            provider: "fake-vault".into(),
            reference: "team/github-token".into()
        })
    );
    assert_eq!(
        gh.target,
        RowTarget::Variable {
            name: "GH_TOKEN".into()
        }
    );
    assert_eq!((gh.key.as_deref(), gh.providers_allowed), (None, true));
    let npm = &vm.variables[1];
    assert_eq!(
        (npm.origin.as_str(), npm.state),
        ("Variable SMITHAGENTS_SECRET_WORK_NPM", "Resolves")
    );
    assert_eq!(
        npm.prefill,
        Some(PointerInput::Env {
            name: "SMITHAGENTS_SECRET_WORK_NPM".into()
        })
    );
    assert_eq!(vm.variables_empty_text, None);
    assert!(
        vm.sign_in_lines.is_empty(),
        "GH_TOKEN and NPM_TOKEN assign no sign-in"
    );
    let names: Vec<&str> = vm.plugins.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Fake Vault", "GitHub", "Jira"]);
    let config = &vm.plugins[0].rows[0];
    assert_eq!(
        (
            config.title.as_str(),
            config.key.as_deref(),
            config.removable,
            config.providers_allowed
        ),
        ("Device configuration", Some("config"), false, false)
    );
    assert_eq!(
        config.target,
        RowTarget::Plugin {
            plugin_id: "fake-vault".into(),
            key: "config".into()
        }
    );
    assert_eq!(config.warning, None, "a plugin's secret has no warning");
    let github = &vm.plugins[1].rows[0];
    assert_eq!(
        (
            github.origin.as_str(),
            github.removable,
            github.prefill.clone()
        ),
        ("GitHub CLI (gh)", false, None)
    );
    assert!(github.providers_allowed);
    assert!(vm.plugins[2].rows[0].removable, "Jira's provider entry");

    // A command is an entry of the file too, and is not filled in.
    let mut o = design_overview();
    o.agent_env = vec![variable("NPM_TOKEN", command("/bin/x", 1))];
    let row = &secrets_vm(&o).variables[0];
    assert_eq!((row.removable, row.prefill.clone()), (true, None));
    assert_eq!((row.state, row.tone), ("Not checked", StateTone::Neutral));
    // A provider that cannot be used is its own sentence; the entries nothing
    // uses are listed in the daemon's order.
    o.providers[0].usable = false;
    o.providers[0].message = Some("Fake Vault is turned off".into());
    o.unused.push(UnusedEntry {
        table: "jira".into(),
        key: "tokn".into(),
    });
    let vm = secrets_vm(&o);
    assert_eq!(vm.providers, ["Fake Vault is turned off"]);
    assert_eq!(
        vm.unused_line.as_deref(),
        Some("secrets.toml has entries nothing uses: gihub.token, jira.tokn.")
    );
    // A provider that cannot be used and says nothing.
    o.providers[0].message = None;
    assert_eq!(secrets_vm(&o).providers, ["Fake Vault: not ready"]);
    // Entries whose list is longer than a line shows: the list is cut at
    // 1024 characters (1023 and `…`), and the line still ends with its
    // period, so it ends `….`. Each entry is 102 characters and 2 more part
    // it from the next: nine entries and 87 characters of the tenth are kept.
    o.unused = (0..10)
        .map(|_| UnusedEntry {
            table: "a".repeat(100),
            key: "k".into(),
        })
        .collect();
    let entries = vec![format!("{}.k", "a".repeat(100)); 10].join(", ");
    assert_eq!(
        secrets_vm(&o).unused_line,
        Some(format!(
            "secrets.toml has entries nothing uses: {}….",
            &entries[..1023]
        ))
    );
    assert!(entries[..1023].ends_with(&"a".repeat(87)));

    // An overview with no plugin and no variable: empty lists, NO_VARIABLES_TEXT.
    let mut o = design_overview();
    o.plugins.clear();
    o.agent_env.clear();
    o.providers.clear();
    o.unused.clear();
    let vm = secrets_vm(&o);
    assert!(vm.variables.is_empty() && vm.plugins.is_empty() && vm.providers.is_empty());
    assert_eq!(vm.variables_empty_text, Some(NO_VARIABLES_TEXT));
    assert_eq!((vm.unused_line, vm.sign_in_lines.len()), (None, 0));
}

#[test]
fn the_daemon_s_warning_is_shown_as_it_says_it_and_is_not_a_state() {
    let vm = secrets_vm(&warned_overview());
    let gateway = vm
        .variables
        .iter()
        .find(|row| row.title == "GATEWAY_URL")
        .unwrap();
    assert_eq!(gateway.warning.as_deref(), Some(DAEMON_WARNING));
    assert_eq!((gateway.state, gateway.tone), ("Resolves", StateTone::Ok));
    assert!(vm
        .variables
        .iter()
        .filter(|row| row.title != "GATEWAY_URL")
        .all(|row| row.warning.is_none()));

    // A sentence and a warning with nothing left once cleaned draw no line.
    let mut o = warned_overview();
    o.agent_env[0].message = Some(" \n ".into());
    o.agent_env[0].warning = Some("\u{200b}".into());
    let row = &secrets_vm(&o).variables[0];
    assert_eq!(row.title, "GATEWAY_URL");
    assert_eq!((row.message.clone(), row.warning.clone()), (None, None));
}

#[test]
fn a_file_that_cannot_be_used_is_said_and_no_variable_is_claimed() {
    let vm = secrets_vm(&unusable_overview());
    assert_eq!(
        vm.file_line.as_deref(),
        Some(
            "secrets.toml cannot be used: it is writable by group or others. Nothing resolves \
             until it is fixed."
        )
    );
    assert!(vm.file_unusable);
    assert!(vm.variables.is_empty());
    assert_eq!(vm.variables_empty_text, Some(VARIABLES_UNREADABLE_TEXT));
    assert_eq!(vm.unused_line, None);
    assert_eq!(
        vm.plugins[1].rows[0].message.as_deref(),
        Some(FILE_SENTENCE)
    );
    assert_eq!(vm.plugins[2].rows[0].state, "Not checked");
    // The daemon gives no sentence, or one with nothing left once cleaned.
    let mut o = unusable_overview();
    for message in [None, Some(" \u{202e} ")] {
        o.file.message = message.map(Into::into);
        assert_eq!(
            secrets_vm(&o).file_line.as_deref(),
            Some("secrets.toml cannot be used. Nothing resolves until it is fixed."),
            "{message:?}"
        );
    }

    // A missing file: file_line None, NO_VARIABLES_TEXT.
    let mut o = design_overview();
    o.file.state = FileState::Missing;
    o.agent_env.clear();
    let vm = secrets_vm(&o);
    assert_eq!((vm.file_line, vm.file_unusable), (None, false));
    assert_eq!(vm.variables_empty_text, Some(NO_VARIABLES_TEXT));
}

#[test]
fn a_sign_in_line_shows_for_each_agent_program_a_variable_assigns() {
    assert_eq!(SIGN_IN_RULES.map(|(program, _)| program), ["Claude Code"]);
    let line = "Claude Code signs in with the variables above: none of the daemon's own Claude \
                Code sign-in variables reaches its agents.";
    assert_eq!(sign_in_line("Claude Code"), line);
    let mut o = design_overview();
    o.agent_env.push(variable(
        "CLAUDE_CODE_OAUTH_TOKEN",
        prov("fake-vault", "team/claude"),
    ));
    assert_eq!(secrets_vm(&o).sign_in_lines, [line]);

    // CLAUDE_CONFIG_DIR assigns too; claude_code_oauth_token (lower case)
    // does not. Two variables of one program give its line once.
    let mut o = design_overview();
    o.agent_env.push(variable(
        "CLAUDE_CONFIG_DIR",
        env("SMITHAGENTS_SECRET_A1_CONFIG"),
    ));
    assert_eq!(secrets_vm(&o).sign_in_lines, [line]);
    o.agent_env.push(variable(
        "ANTHROPIC_API_KEY",
        prov("fake-vault", "team/claude"),
    ));
    assert_eq!(secrets_vm(&o).sign_in_lines, [line]);
    let mut o = design_overview();
    o.agent_env.push(variable(
        "claude_code_oauth_token",
        prov("fake-vault", "team/claude"),
    ));
    assert!(secrets_vm(&o).sign_in_lines.is_empty());
}

#[test]
fn the_form_offers_what_the_daemon_accepts() {
    let o = design_overview();
    let vault = PointsTo::Provider {
        plugin_id: "fake-vault".into(),
    };
    assert_eq!(
        points_to_choices(&o, true),
        [
            (PointsTo::Variable, "A variable of the daemon".to_owned()),
            (vault.clone(), "Fake Vault".to_owned()),
        ]
    );
    assert_eq!(
        points_to_choices(&o, false),
        [(PointsTo::Variable, "A variable of the daemon".to_owned())]
    );
    assert_eq!(
        field_label(&PointsTo::Variable, &o, true),
        (
            "Variable name".to_owned(),
            Some("SMITHAGENTS_SECRET_WORK_NPM".to_owned())
        )
    );
    assert_eq!(
        field_label(&vault, &o, true),
        ("Path".to_owned(), Some("team/github-token".to_owned()))
    );
    // A provider that gives no example has no placeholder.
    let mut bare = design_overview();
    bare.providers[0].reference_example = None;
    assert_eq!(field_label(&vault, &bare, true), ("Path".to_owned(), None));
    let gh = secrets_vm(&o).variables[0].clone();
    assert_eq!(
        form_start(gh.prefill.as_ref(), &o, true),
        (vault.clone(), "team/github-token".to_owned())
    );
    assert_eq!(
        form_start(gh.prefill.as_ref(), &o, false),
        (PointsTo::Variable, String::new())
    );
    assert_eq!(
        form_start(None, &o, true),
        (PointsTo::Variable, String::new())
    );
    let npm = secrets_vm(&o).variables[1].clone();
    assert_eq!(
        form_start(npm.prefill.as_ref(), &o, false),
        (PointsTo::Variable, "SMITHAGENTS_SECRET_WORK_NPM".to_owned())
    );
    assert_eq!(
        pointer_of(&PointsTo::Variable, "  SMITHAGENTS_SECRET_A1_X \n"),
        Some(PointerInput::Env {
            name: "SMITHAGENTS_SECRET_A1_X".into()
        })
    );
    assert_eq!(
        pointer_of(&vault, "team/a1"),
        Some(PointerInput::Provider {
            provider: "fake-vault".into(),
            reference: "team/a1".into()
        })
    );
    assert_eq!(pointer_of(&PointsTo::Variable, "   "), None);
    assert_eq!(pointer_of(&vault, ""), None);
    assert_eq!(
        (new_variable_name(" GH_TOKEN "), new_variable_name("")),
        (Some("GH_TOKEN".to_owned()), None)
    );
    assert_eq!(new_variable_name(" \t "), None);

    // A provider origin whose reference holds U+202E prefills nothing.
    let mut odd = design_overview();
    odd.agent_env[0].origin = prov("fake-vault", "team/\u{202e}x");
    let row = secrets_vm(&odd).variables[0].clone();
    assert_eq!(row.prefill, None);
    assert_eq!(
        form_start(row.prefill.as_ref(), &odd, true),
        (PointsTo::Variable, String::new())
    );

    // A provider that is no longer listed: the form starts on the variable.
    let mut gone = design_overview();
    gone.providers.clear();
    assert_eq!(
        form_start(gh.prefill.as_ref(), &gone, true),
        (PointsTo::Variable, String::new())
    );
    assert_eq!(points_to_choices(&gone, true).len(), 1);
}

/// One rule decides the choice in effect, for the field's label and for
/// what Save sends: a provider no longer listed, or one a row may not
/// offer, is the variable for both.
#[test]
fn the_label_and_the_pointer_follow_the_same_choice() {
    let o = design_overview();
    let vault = PointsTo::Provider {
        plugin_id: "fake-vault".into(),
    };
    let variable_label = (
        "Variable name".to_owned(),
        Some("SMITHAGENTS_SECRET_WORK_NPM".to_owned()),
    );
    let env_pointer = Some(PointerInput::Env {
        name: "SMITHAGENTS_SECRET_A1_X".into(),
    });

    // Listed and allowed: both are the provider's.
    assert_eq!(chosen(&vault, &o, true), vault);
    assert_eq!(
        field_label(&vault, &o, true),
        ("Path".to_owned(), Some("team/github-token".to_owned()))
    );
    assert_eq!(
        pointer_of(&chosen(&vault, &o, true), "team/a1"),
        Some(PointerInput::Provider {
            provider: "fake-vault".into(),
            reference: "team/a1".into()
        })
    );

    // Gone from the overview while the form is open: both are the
    // variable's, the field's text kept.
    let mut gone = design_overview();
    gone.providers.clear();
    assert_eq!(chosen(&vault, &gone, true), PointsTo::Variable);
    assert_eq!(field_label(&vault, &gone, true), variable_label);
    assert_eq!(
        pointer_of(&chosen(&vault, &gone, true), "SMITHAGENTS_SECRET_A1_X"),
        env_pointer
    );

    // Not allowed for the row (a provider's own secret): the variable.
    assert_eq!(chosen(&vault, &o, false), PointsTo::Variable);
    assert_eq!(field_label(&vault, &o, false), variable_label);
    assert_eq!(
        pointer_of(&chosen(&vault, &o, false), "SMITHAGENTS_SECRET_A1_X"),
        env_pointer
    );

    // The variable is always itself.
    for (overview, allowed) in [(&o, true), (&o, false), (&gone, true)] {
        assert_eq!(
            chosen(&PointsTo::Variable, overview, allowed),
            PointsTo::Variable
        );
    }
}

/// A pointer is sent only as it will be shown: one the cleaner would show
/// otherwise is not sent, and the field says why.
#[test]
fn a_pointer_that_cannot_be_shown_as_typed_is_not_sent() {
    let vault = PointsTo::Provider {
        plugin_id: "fake-vault".into(),
    };
    let over = "x".repeat(1025);
    for field in [
        "team/a\u{200b}b",
        "team/a\u{202e}b",
        "team/a\nb",
        "team/a  b",
        over.as_str(),
    ] {
        assert_eq!(
            pointer_problem(field),
            Some(POINTER_NOT_AS_TYPED),
            "{field:?}"
        );
        assert_eq!(pointer_of(&vault, field), None, "{field:?}");
        assert_eq!(pointer_of(&PointsTo::Variable, field), None, "{field:?}");
    }

    // An ordinary name, an ordinary reference with one inner space, and a
    // reference at the bound are sent, trimmed.
    let at_bound = "x".repeat(1024);
    for (choice, field, pointer) in [
        (
            PointsTo::Variable,
            " SMITHAGENTS_SECRET_A1_X\n",
            PointerInput::Env {
                name: "SMITHAGENTS_SECRET_A1_X".into(),
            },
        ),
        (
            vault.clone(),
            "team/a b",
            PointerInput::Provider {
                provider: "fake-vault".into(),
                reference: "team/a b".into(),
            },
        ),
        (
            vault.clone(),
            at_bound.as_str(),
            PointerInput::Provider {
                provider: "fake-vault".into(),
                reference: at_bound.clone(),
            },
        ),
    ] {
        assert_eq!(pointer_problem(field), None, "{field:?}");
        assert_eq!(pointer_of(&choice, field), Some(pointer), "{field:?}");
    }
    // An empty field has no problem, and no pointer.
    for field in ["", " \t "] {
        assert_eq!(pointer_problem(field), None);
        assert_eq!(pointer_of(&vault, field), None);
    }
}

/// A name and a reference that hold a line break, a right-to-left override
/// or more characters than a row shows: the row shows each cleaned and cut,
/// sends back the daemon's text as it came, and offers none for editing.
#[test]
fn a_row_shows_the_daemon_s_text_cleaned_and_sends_it_back_as_it_came() {
    let long_name = format!("SMITHAGENTS_SECRET_{}", "A".repeat(200));
    let long_reference = format!("team/{}", "x".repeat(1100));
    let cut_name = format!("{}…", &long_name[..127]);
    let cut_reference = format!("{}…", &long_reference[..1023]);
    let names = [
        ("SMITHAGENTS_SECRET_A1\nX", "SMITHAGENTS_SECRET_A1 X"),
        ("SMITHAGENTS_SECRET_A1\u{202e}X", "SMITHAGENTS_SECRET_A1 X"),
        (long_name.as_str(), cut_name.as_str()),
    ];
    let references = [
        ("team/\na1", "team/ a1"),
        ("team/\u{202e}a1", "team/ a1"),
        (long_reference.as_str(), cut_reference.as_str()),
    ];
    let mut o = design_overview();
    o.agent_env = names
        .iter()
        .map(|(name, _)| variable(name, env(name)))
        .chain(
            references
                .iter()
                .map(|(reference, _)| variable("GH_TOKEN", prov("fake-vault", reference))),
        )
        .collect();
    let vm = secrets_vm(&o);
    for (row, (name, shown)) in vm.variables.iter().zip(names) {
        assert_eq!(row.title, shown);
        assert_eq!(row.origin, format!("Variable {shown}"));
        assert_eq!(row.target, RowTarget::Variable { name: name.into() });
        assert_eq!(row.prefill, None, "{name:?}");
    }
    for (row, (reference, shown)) in vm.variables[names.len()..].iter().zip(references) {
        assert_eq!(row.origin, format!("Fake Vault: {shown}"));
        assert_eq!(row.prefill, None, "{reference:?}");
        assert_eq!(
            form_start(row.prefill.as_ref(), &o, true),
            (PointsTo::Variable, String::new())
        );
    }
    assert_eq!(vm.variables.len(), names.len() + references.len());

    // A plugin's name, a secret's label and its key are shown cleaned; the
    // row's target is the daemon's id and key as they came.
    let mut o = design_overview();
    o.plugins[1].name = "Git\nHub".into();
    o.plugins[1].secrets[0].label = "GitHub\u{202e}sign-in".into();
    o.plugins[1].secrets[0].key = "to\nken".into();
    let group = &secrets_vm(&o).plugins[1];
    assert_eq!(
        (group.plugin_id.as_str(), group.name.as_str()),
        ("github", "Git Hub")
    );
    let row = &group.rows[0];
    assert_eq!(
        (row.title.as_str(), row.key.as_deref()),
        ("GitHub sign-in", Some("to ken"))
    );
    assert_eq!(
        row.target,
        RowTarget::Plugin {
            plugin_id: "github".into(),
            key: "to\nken".into()
        }
    );
}

#[test]
fn a_refusal_shows_the_daemon_s_own_sentence_on_one_clean_line() {
    let said = "A variable's name is a letter or _, then up to 127 letters, digits or _.";
    assert_eq!(
        secret_error_text(&api_error(400, "invalid_variable", said)),
        said
    );
    assert_eq!(
        secret_error_text(&api_error(409, "secrets_file_unusable", FILE_SENTENCE)),
        FILE_SENTENCE
    );
    let long = format!("one\ntwo {}", "é".repeat(400));
    let text = secret_error_text(&api_error(409, "secrets_file_unusable", &long));
    assert!(!text.contains('\n') && text.ends_with('…'));
    assert_eq!(text.chars().count(), 301);
    assert_eq!(
        secret_error_text(&api_error(400, "invalid_pointer", "a\u{202e}b")),
        "a b"
    );
    assert_eq!(
        secret_error_text(&api_error(502, "http_502", "<html>a proxy</html>")),
        "The daemon could not do that."
    );
    assert_eq!(
        secret_error_text(&api_error(400, "invalid_pointer", " \u{202e} ")),
        "The daemon could not do that.",
        "a sentence with nothing to show"
    );
    assert_eq!(
        secret_error_text(&LinkError::NotConnected),
        "Not connected to the daemon"
    );
    assert_eq!(
        secret_error_text(&LinkError::Stopped),
        "The daemon link has stopped"
    );
    // A transport failure is the shell's sentence: none of its detail (the
    // request's address can hold a variable's name).
    let http = reqwest::Client::new()
        .get("not a url")
        .build()
        .expect_err("an invalid URL is a reqwest error");
    assert_eq!(
        secret_error_text(&LinkError::Client(ClientError::Http(http))),
        "Could not reach the daemon"
    );
    let ws = LinkError::Client(ClientError::Ws(
        tokio_tungstenite::tungstenite::Error::ConnectionClosed,
    ));
    assert_eq!(secret_error_text(&ws), "Could not reach the daemon");
    let file = LinkError::Client(ClientError::File {
        path: "/path/to/file".into(),
        source: std::io::Error::other("gone"),
    });
    assert_eq!(
        secret_error_text(&file),
        "A file to upload could not be opened"
    );
}
